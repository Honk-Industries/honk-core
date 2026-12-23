#!/bin/sh
# skein-mock.sh: prints static scenes of the skein terminal interface so the
# design can be judged in a real terminal and font. Design artifact only:
# no network, no files written, nothing executed beyond printf.
#
# Usage:  sh skein-mock.sh                     step through scenes (Enter = next, q = quit)
#         sh skein-mock.sh 3                   show one scene
#         sh skein-mock.sh | less -R           page through everything at once
#         SKEIN_ACCENT=256|truecolor|ansi sh skein-mock.sh
#         SKEIN_BELL=0 sh skein-mock.sh         (silence the one bell)

E=$(printf '\033')
N="${E}[0m"; D="${E}[2m"; B="${E}[1m"; V="${E}[7m"; S="${E}[9m"
G="${E}[32m"; R="${E}[31m"
case "${SKEIN_ACCENT:-256}" in
  truecolor) O="${E}[38;2;255;140;0m" ;;
  ansi)      O="${E}[33m" ;;
  *)         O="${E}[38;5;208m" ;;
esac

# Step mode only when writing to a terminal; piped output prints everything.
if [ -t 1 ]; then STEP=1; else STEP=0; fi

hdr() {
  [ "$STEP" = 1 ] && printf '%s[H%s[2J' "$E" "$E"
  printf '\n%s── %s%s\n\n' "$D" "$1" "$N"
}

next() {
  [ "$STEP" = 1 ] || return 0
  printf '\n\n%s── ⏎ next · q quit%s ' "$D" "$N"
  read ans </dev/tty || exit 0
  [ "$ans" = q ] && { printf '\n'; exit 0; }
  return 0
}

scene1() {
hdr "1 · a normal turn"
cat <<EOF
${B}%${N} run the workspace tests and fix whatever fails

\$ cargo test --workspace                                     ${R}101${N}   ${D}48.2s${N}
  ${D}└${N} 2 failed: ledger::settle_partial, ledger::replay_unknown
    ${D}… +212 lines · ^o 3${N}
< crates/ledger/src/settle.rs  crates/ledger/src/replay.rs
${D}¤ 0 of 39,459 prompt tok cached · prefix unchanged${N}              ~1.60 m\$
  ${D}\`${N}replay()${D}\`${N} treats a missing cost as ${D}**${N}${B}zero${N}${D}**${N}, so the second settle
  books it again as actual.
> crates/ledger/src/replay.rs                                      ${G}+4${N} ${R}−1${N}
\$ cargo test --workspace                                       0   ${D}44.9s${N}
  Both pass; ${D}\`${N}settle_partial${D}\`${N} had the same root cause.
${D}─────────────────${N} ▁▁█▁ 4 req · 1,238 out · 73% cached · ~1.95 m\$ · 1m42s

${B}%${N} █
  ${D}@dev · seatbelt · v4.1-flash@fireworks            41.2k tok ·${N} ~9.41 m\$
EOF
}

scene2() {
hdr "2 · an approval, and a hard deny"
if [ "${SKEIN_BELL:-1}" = 1 ]; then printf '\a'; fi
cat <<EOF
${O}!${N} \$ cargo clean -p ledger                             ${D}@dev 3f9c1e2 · ask${N}
    ${O}wants  write ./target/**${N}        ${D}has  read ./**  write ./crates/**${N}
    ${D}why${N}    "stale artifacts after the lockfile bump"
    ${B}y${N} allow once   ${B}n${N} deny   ${B}e${N} edit first              ${D}4th time · /policy${N}

${B}×${N} ${D}${S}\$ cat .env${N}                                     ${D}hard_deny · not askable${N}
EOF
}

scene3() {
hdr "3 · a dropped stream: unknown cost, lower-bound total"
cat <<EOF
  ${D}\`${N}replay()${D}\`${N} treats a missing cost as zero, so the second settle books
  it ag
${O}!${N} stream dropped after 214 tok · cost ${B}?${N} · not retried
    ${B}r${N} send again   ${B}x${N} end turn   ${B}^o${N} details
${D}──────────────────────────────${N} ▁▁? 3 req · ≥ 168 µ\$ · 6.1s · interrupted
EOF
}

scene4() {
hdr "4 · resuming a thread with an uncertain effect"
cat <<EOF
${B}%${N} /resume 7c2e
${O}!${N} ${B}uncertain${N} \$ git push origin main                         ${D}intent 2h ago${N}
    no receipt · the worker exited before settlement · ${B}not retried${N}
    ${D}authority rechecked:${N} @dev 9e1d4a0 ${D}(was 3f9c1e2)${N} now asks for push
    ${B}y${N} it happened   ${B}n${N} it didn't   ${B}l${N} leave open   ${B}^o${N} inspect
EOF
}

scene5() {
hdr "5 · skein on Lando2 today: no sandbox"
cat <<EOF
${B}#${N} @infra is the zfs scrub finished?█
  ${D}→ @infra 3f9c1e2 ·${N} ${V}NO SANDBOX${N} ${D}· net open · 2 tools${N}

${B}#${N} █
  ${D}@infra ·${N} ${V}NO SANDBOX${N} ${D}· v4.1-flash@fireworks         12.0k tok ·${N} ~640 µ\$
EOF
}

scene6() {
hdr "6 · money notation"
cat <<EOF
  58.875 µ\$      exact: shown in full because it fits
  ~1.60 m\$       rounded actual; the ledger keeps the exact value
  ~1.20 \$        larger amounts switch units
  free           verified zero (cache hit, verified local run)
  ${B}?${N}              unknown; never printed as 0
  ≥ 168 µ\$       total containing a ?; rounds down, stays a lower bound
  ≤ 3.99 m\$      reservation; rounds up, stays an upper bound
  ${O}held ≤ 357 m\$${N}  liability kept while unresolved; rounds up
  ${O}! breach${N}       ~5.12 m\$ reported > 4.00 m\$ reserved; both kept
EOF
}

scene7() {
hdr "7 · font and color check"
cat <<EOF
  glyphs   % > # \$ < ? ~ @ ¤ × ! · − µ\$ m\$ ≤ ≥ ∩ → ─ └ ├ … ⏎ ⎋
  strip    ▁▂▃▄▅▆▇█
  accent   ${E}[38;5;208m! 256-color${N}   ${E}[38;2;255;140;0m! truecolor${N}   ${E}[33m! ansi yellow${N}
  weights  normal  ${D}dim${N}  ${B}bold${N}  ${V}reverse${N}  ${S}struck${N}  ${G}+add${N}  ${R}−del${N}
  width (72 columns):
........10........20........30........40........50........60........70..
EOF
}

case "${1:-all}" in
  1) scene1 ;; 2) scene2 ;; 3) scene3 ;; 4) scene4 ;;
  5) scene5 ;; 6) scene6 ;; 7) scene7 ;;
  *) for n in 1 2 3 4 5 6 7; do "scene$n"; [ "$n" = 7 ] || next; done ;;
esac
printf '\n'
