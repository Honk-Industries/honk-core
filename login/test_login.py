"""Tests for skein-login. Offline: OpenAI is a mock on this machine, and the browser is a function."""
import hashlib, http.server, importlib.machinery, importlib.util, json, os, random, socket, stat, tempfile
import threading, time, unittest, urllib.error, urllib.parse, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
loader = importlib.machinery.SourceFileLoader("skein_login", os.path.join(HERE, "skein-login"))
login = importlib.util.module_from_spec(importlib.util.spec_from_loader("skein_login", loader))
loader.exec_module(login)


def prime(rng, bits):
    while True:
        p = rng.getrandbits(bits) | 1 | (3 << (bits - 2))
        if all(p % q for q in (3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37)) and p % 65537 != 1 and all(
                pow(a, p - 1, p) == 1 for a in (2, 3, 5)):
            return p


class Key:
    """A throwaway RSA key. Fixed seed: it protects nothing."""

    def __init__(self, seed, bits=2048):
        rng = random.Random(seed)
        p, q = prime(rng, bits // 2), prime(rng, bits // 2)
        self.n, self.d = p * q, pow(65537, -1, (p - 1) * (q - 1))
        self.size = bits // 8

    def jwk(self, kid="k1"):
        return {"kty": "RSA", "kid": kid, "n": login.b64(self.n.to_bytes(self.size, "big")), "e": "AQAB"}

    def sign(self, claims, header=None):
        header = header or {"alg": "RS256", "kid": "k1"}
        signed = ".".join(login.b64(json.dumps(p).encode()) for p in (header, claims))
        digest = bytes.fromhex("3031300d060960864801650304020105000420") + hashlib.sha256(signed.encode()).digest()
        block = b"\0\1" + b"\xff" * (self.size - len(digest) - 3) + b"\0" + digest
        number = pow(int.from_bytes(block, "big"), self.d, self.n)
        return signed + "." + login.b64(number.to_bytes(self.size, "big"))


KEY, OTHER = Key(1), Key(2)


class OpenAI:
    """The token and key endpoints, and a browser that comes back at once."""

    def __init__(self, test):
        self.asked, self.forms = [], []
        self.claims, self.tokens, self.callback = {}, {}, {}
        self.signer, self.status = KEY, 200
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def reply(self, status, body):
                raw = json.dumps(body).encode()
                self.send_response(status)
                self.send_header("Content-Length", str(len(raw)))
                if status == 302:
                    self.send_header("Location", "/keys")
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self):
                self.reply(200, {"keys": [KEY.jwk()]})

            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"])).decode()
                form = dict(urllib.parse.parse_qsl(body))
                outer.forms.append(form)
                self.reply(outer.status, outer.answer(form))

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        test.addCleanup(self.server.server_close)
        test.addCleanup(self.server.shutdown)
        base = f"http://127.0.0.1:{self.server.server_port}"
        for name, value in (("TOKEN", base + "/token"), ("JWKS", base + "/keys")):
            test.addCleanup(setattr, login, name, getattr(login, name))
            setattr(login, name, value)

    def answer(self, form):
        claims = {"iss": login.ISSUER, "aud": form["client_id"], "sub": "user-1", "email": "a@example.com",
                  "exp": int(time.time()) + 600, "nonce": self.asked[-1]["nonce"], **self.claims}
        return {"access_token": "access-1", "refresh_token": "refresh-1", "expires_in": 3600,
                "scope": login.SCOPES, "id_token": self.signer.sign(claims), **self.tokens}

    def browser(self, url):
        ask = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))
        self.asked.append(ask)
        back = {"code": "code-1", "state": ask["state"], "client_id": "oaiapp_1", **self.callback}
        query = urllib.parse.urlencode({k: v for k, v in back.items() if v is not None})
        self.status_seen = []

        def come_back():
            for address in (ask["redirect_uri"].replace("/auth/", "/other/") + "?" + query,
                            ask["redirect_uri"] + "?" + query):
                try:
                    with urllib.request.urlopen(address, timeout=5) as r:
                        self.status_seen.append(r.status)
                except urllib.error.HTTPError as e:
                    self.status_seen.append(e.code)
                except OSError:
                    pass
        threading.Thread(target=come_back, daemon=True).start()


class SignIn(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.path = os.path.join(self.dir.name, "config", "chatgpt.json")
        self.openai = OpenAI(self)

    def run_it(self, wait=5):
        return login.sign_in(self.path, self.openai.browser, wait=wait)

    def saved(self):
        with open(self.path, encoding="utf-8") as f:
            return json.load(f)

    def refuses(self, why):
        with self.assertRaises(login.Refused) as caught:
            self.run_it(wait=1)
        self.assertIn(why, str(caught.exception))
        for secret in ("access-1", "refresh-1", "code-1"):
            self.assertNotIn(secret, str(caught.exception))
        self.assertNotIn("access_token", self.saved())

    def test_a_first_sign_in_registers_and_saves_what_skein_reads(self):
        self.run_it()
        ask, form, saved = self.openai.asked[0], self.openai.forms[0], self.saved()
        self.assertEqual((ask["client_id"], ask["agent_name_hint"]), ("dynamic_agent_client", "Skein"))
        self.assertTrue(ask["redirect_uri"].startswith("http://127.0.0.1:"))
        self.assertEqual(ask["code_challenge"], login.b64(hashlib.sha256(form["code_verifier"].encode()).digest()))
        self.assertEqual((form["client_id"], form["code"]), ("oaiapp_1", "code-1"))
        self.assertEqual((form["redirect_uri"], form["resource"]), (ask["redirect_uri"], login.RESOURCE))
        self.assertEqual((saved["access_token"], saved["refresh_token"]), ("access-1", "refresh-1"))
        self.assertEqual((saved["client_id"], saved["subject"]), ("oaiapp_1", "user-1"))
        self.assertAlmostEqual(saved["expires_at"], time.time() + 3600, delta=5)
        self.assertNotIn("id_token", saved)
        self.assertEqual(stat.S_IMODE(os.stat(self.path).st_mode), 0o600)
        self.assertEqual(self.openai.status_seen[0], 404, "another path is not the callback")

    def test_a_later_sign_in_keeps_the_registration_and_clears_a_spent_renewal(self):
        self.run_it()
        first = self.saved()
        login.save(self.path, {**first, "renewal_started": 1})
        self.openai.callback = {"client_id": None}
        self.run_it()
        ask, saved = self.openai.asked[1], self.saved()
        self.assertEqual((ask["client_id"], saved["client_id"]), ("oaiapp_1", "oaiapp_1"))
        self.assertNotIn("agent_name_hint", ask)
        self.assertNotIn("id_token_hint", ask)
        self.assertEqual(ask["ext_agent_host_id"], first["ext_agent_host_id"])
        self.assertNotIn("renewal_started", saved)
        for fresh in ("state", "nonce", "code_challenge"):
            self.assertNotEqual(self.openai.asked[0][fresh], ask[fresh])

    def test_another_account_or_registration_cannot_replace_the_saved_one(self):
        self.run_it()
        before = self.saved()
        for claims, callback, why in [({"sub": "user-2"}, {}, "different ChatGPT account"),
                                      ({}, {"client_id": "oaiapp_2"}, "different registration")]:
            self.openai.claims, self.openai.callback = claims, callback
            with self.assertRaisesRegex(login.Refused, why):
                self.run_it()
            self.assertEqual(self.saved(), before)

    def test_only_the_browser_we_sent_is_answered(self):
        self.openai.callback = {"state": "guess"}
        self.refuses("no answer from the browser")
        self.assertEqual(self.openai.forms, [], "no code is exchanged")

    def test_idle_and_slow_connections_change_nothing(self):
        stop, busy = threading.Event(), []

        def browser(url, answer=self.openai.browser):
            port = urllib.parse.urlsplit(dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))["redirect_uri"]).port
            for _ in range(3):
                busy.append(socket.create_connection(("127.0.0.1", port)))

            def drip():
                while not stop.wait(0.05):
                    try:
                        busy[0].send(b"G")
                    except OSError:
                        return
            threading.Thread(target=drip, daemon=True).start()
            if answer:
                answer(url)
        try:
            began = time.monotonic()
            login.sign_in(self.path, browser, wait=5)
            self.assertLess(time.monotonic() - began, 3, "the real answer does not wait for them")
            began = time.monotonic()
            with self.assertRaisesRegex(login.Refused, "in time"):
                login.sign_in(self.path, lambda url: browser(url, None), wait=1)
            self.assertLess(time.monotonic() - began, 3, "nor does the time limit")
        finally:
            stop.set()
            for s in busy:
                s.close()

    def test_a_repeated_parameter_is_not_an_answer(self):
        real = self.openai.browser

        def browser(url):
            ask = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))
            with self.assertRaises(urllib.error.HTTPError) as e:
                urllib.request.urlopen(f"{ask['redirect_uri']}?state={ask['state']}&state=&code=evil", timeout=5)
            e.exception.close()
            real(url)
        login.sign_in(self.path, browser, wait=5)
        self.assertEqual([f["code"] for f in self.openai.forms], ["code-1"])

    def test_a_refusal_in_the_browser_exchanges_nothing(self):
        self.openai.callback = {"code": None, "error": "access_denied"}
        self.refuses("access_denied")
        self.assertEqual(self.openai.forms, [])

    def test_an_incomplete_registration_is_refused(self):
        for issued in (None, "dynamic_agent_client"):
            self.openai.callback = {"client_id": issued}
            self.refuses("did not issue a client id")

    def test_the_plan_permission_and_every_token_are_required(self):
        for tokens, why in [({"scope": "openid email"}, "without permission"), ({"refresh_token": None}, "no usable tokens"),
                            ({"access_token": ""}, "no usable tokens"), ({"expires_in": "3600"}, "no usable tokens")]:
            self.openai.tokens = tokens
            self.refuses(why)

    def test_token_endpoint_errors_and_redirects_are_refused(self):
        self.openai.tokens = {"error": "invalid_grant"}
        for status in (400, 302, 500):
            self.openai.status = status
            self.refuses(f"{status} (invalid_grant)")

    def test_a_wrong_identity_is_refused(self):
        for claims, why in [({"iss": "https://evil.example"}, "issuer"), ({"aud": "oaiapp_9"}, "audience"),
                            ({"aud": ["oaiapp_1", "oaiapp_9"]}, "audience"), ({"exp": 1}, "expiry"),
                            ({"exp": None}, "expiry"), ({"exp": True}, "expiry"), ({"exp": float("inf")}, "expiry"),
                            ({"nonce": "old"}, "nonce"), ({"nonce": "\ud800"}, "nonce"), ({"nonce": None}, "nonce"),
                            ({"sub": ""}, "subject")]:
            self.openai.claims = claims
            self.refuses(why)
        self.openai.claims, self.openai.signer = {}, OTHER
        self.refuses("signature")


class Signature(unittest.TestCase):
    claims = {"iss": login.ISSUER, "aud": "c", "sub": "s", "exp": 2_000_000_000, "nonce": "n"}

    def check(self, token, keys=None):
        return login.verified_identity(token, {"keys": keys or [KEY.jwk()]}, "c", "n", 1_900_000_000)

    def test_only_a_sound_rs256_signature_is_believed(self):
        good = KEY.sign(self.claims)
        self.assertEqual(self.check(good)["sub"], "s")
        head, body, signature = good.split(".")
        changed = login.b64(json.dumps({**self.claims, "sub": "x"}).encode())
        flipped = bytearray(login.unb64(signature))
        flipped[-1] ^= 1
        none = login.b64(json.dumps({"alg": "none", "kid": "k1"}).encode())
        bigger = login.b64((int.from_bytes(login.unb64(signature), "big") + KEY.n).to_bytes(257, "big"))
        for name, bad in {
            "changed claims": f"{head}.{changed}.{signature}", "changed signature": f"{head}.{body}.{login.b64(bytes(flipped))}",
            "no signature": f"{head}.{body}.", "alg none": f"{none}.{body}.", "not reduced": f"{head}.{body}.{bigger}",
            "HS256": KEY.sign(self.claims, {"alg": "HS256", "kid": "k1"}), "unknown key": KEY.sign(self.claims, {"alg": "RS256", "kid": "k2"}),
            "no kid": KEY.sign(self.claims, {"alg": "RS256"}), "two parts": f"{head}.{body}", "empty": "", "absent": None,
            "padding": good + "==", "stray character": good + "!", "new line": good + "\n",
            "a list": KEY.sign([]), "null": KEY.sign(None), "a string": KEY.sign("sub"),
            "deeply nested": login.b64(b"[" * 200_000) + "." + body + "." + signature,
        }.items():
            with self.subTest(name), self.assertRaisesRegex(login.Refused, "signature"):
                self.check(bad)

    def test_a_weak_or_ambiguous_key_is_refused(self):
        small = Key(3, 1024)
        with self.assertRaises(login.Refused):
            self.check(small.sign(self.claims), [small.jwk()])
        with self.assertRaises(login.Refused):
            self.check(KEY.sign(self.claims), [KEY.jwk(), OTHER.jwk()])


if __name__ == "__main__":
    unittest.main()
