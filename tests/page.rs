//! What of a page a model is given. The cases of broken nesting are those by which the parser was
//! chosen; what is right in each was held against the full tree of html5ever.

use skein::page::{html, other, outline, passages, Text};
use skein::web::{Address, Links};
use std::time::Instant;

fn read(page: &str) -> (Text, Links) {
    let mut links = Links::new(Address::parse("https://a.example/dir/page").unwrap(), Vec::new());
    (html(page, &mut links), links)
}

fn text(page: &str) -> String {
    read(page).0.text
}

#[test]
fn what_a_page_hides_stays_out_and_what_it_shows_stays_in() {
    for (what, page) in [
        ("plain", "<div hidden>HID</div>SHOWN"),
        ("a paragraph without an end", "<div><p hidden>HID<p>SHOWN</div>"),
        ("ended by a block", "<p style='display: none'>HID<div>SHOWN</div>"),
        ("an item", "<ul><li hidden>HID<li>SHOWN</ul>"),
        ("a cell", "<table><tr><td hidden>HID<td>SHOWN</table>"),
        ("one in another", "<div hidden><div>HID</div>HID</div>SHOWN"),
        ("an end of nothing", "<div hidden></span>HID</p>HID</section>HID</div>SHOWN"),
        ("ended by what is around it", "<section><p hidden>HID</section>SHOWN"),
        ("also a block", "<section><div hidden>HID</section>SHOWN"),
        ("also a word", "<div><span hidden>HID</div>SHOWN"),
        ("a script in it", "<div hidden><script></div></script>HID</div>SHOWN"),
        ("a comment", "<!-- HID -->SHOWN<!-->SHOWN<!-- HID --!>SHOWN"),
        ("a bracket in a value", "<div title='>' hidden>HID</div>SHOWN"),
        ("in capitals", "<DIV HIDDEN>HID</DIV>SHOWN"),
        ("in letters of its own", "<div style='display&#58;none'>HID</div>SHOWN"),
        ("in other ways", "<i style='opacity:0.0'>HID</i><i style='font-size: 0px !important'>HID</i>SHOWN"),
        ("nearly", "<i style='opacity:0.5;font-size:10px'>SHOWN</i>"),
        ("a template", "<template>HID</template>SHOWN"),
        ("with nothing in it", "<div hidden><br><img>HID</div>SHOWN"),
        ("with a stroke", "<div hidden/>HID</div>SHOWN"),
        ("across", "<b hidden>HID<p>HID</b>SHOWN"),
        ("to the end", "SHOWN<div hidden>HID<p>HID"),
        ("a field", "<textarea>HID</textarea>SHOWN"),
        ("without scripts", "<noscript>SHOWN</noscript>"),
        ("a picture", "<svg><title>HID</title><text>HID</text></svg>SHOWN"),
        ("a style", "<style>HID</style><script>if (a<b) '</scrip' HID</script>SHOWN"),
        ("never opened", "</div></p></table></main>SHOWN"),
        ("cut off", "SHOWN<a href='HID"),
    ] {
        let out = text(page);
        assert!(!out.contains("HID"), "{what}: {out:?}");
        assert_eq!(out.matches("SHOWN").count(), page.matches("SHOWN").count(), "{what}: {out:?}");
    }
    assert_eq!(read("<p hidden>a<p>b<div hidden>c</div>").0.hidden, 2);
}

#[test]
fn headings_lists_tables_and_code_keep_their_form() {
    let page = "<title>\n A &lt;b&gt; </title><h2>Limits &mdash; all</h2><p>One\n two<br>three</p>\
        <ul><li>a<ul><li>b</ul><li></li><li><p>c</p></ul>\
        <table><tr><th>What</th><th>Most</th></tr><tr><td><p>columns</p></td><td></td><td>2000<sup>1</sup></td></tr></table>\
        <pre>\n<b>fn</b> main() {\n    <a href=/x>x</a>();\n\n}\n</pre>after <code>a  b</code>";
    let (t, _) = read(page);
    assert_eq!(t.title.as_deref(), Some("A <b>"));
    let want = "## Limits — all\n\nOne two\nthree\n\n- a\n  - b\n- c\n\n| What | Most\n| columns | | 2000^1\n\n\
                ```\nfn main() {\n    x();\n\n}\n```\nafter a b";
    assert_eq!(t.text, want);
    assert_eq!(t.labels, [(1, "x".to_string())], "in code a number would change it, so it only stands at the end");
}

#[test]
fn a_note_at_a_number_is_no_digit_of_it() {
    for (page, want) in [
        ("$3.00<sup>1</sup> per million", "$3.00^1 per million"),
        ("10<sup>9</sup> tokens", "10^9 tokens"),
        ("x<sup>2</sup>, H<sub>2</sub>O, log<sub>2</sub> 8, 5<sub>10</sub>", "x^2, H2O, log2 8, 5_10"),
        ("free<sup><a href='#n'>[1]</a></sup>", "free[1]"),
        ("$15<sup>†</sup>", "$15†"),
        ("<del>$5</del> $4", "~~$5~~ $4"),
        ("10<sup>-6</sup> s, 10<sup>6</sup>5", "10^-6 s, 10^6 5"),
        // A formula in its own short form, or so that its parts can't be taken for one number.
        ("<math alttext='d_{k}=64'><msub><mi>d</mi><mi>k</mi></msub></math> long", "d_{k}=64 long"),
        ("<math><mfrac><mn>1</mn><mn>2</mn></mfrac></math> of 10", "frac( 1 2) of 10"),
        ("<a href=#x><img alt='Yes, it can'></a> <img alt=''>", "[picture: Yes, it can]"),
    ] {
        assert_eq!(text(page), want);
    }
}

#[test]
fn a_cell_of_several_rows_or_columns_stands_in_each() {
    let page = "<table><tr><th colspan=2>MODEL<th>flash<th>pro<tr><td colspan=2>CONTEXT<td colspan=2>1M\
        <tr><td rowspan=2>MISS<td>OFF-PEAK<td>$0.15<td>$0.66<tr><td>PEAK<td>$0.3<td>$1.32\
        <tr><td>HIT<td rowspan=2>ANY<td>$1<td rowspan=2><tr><td>OUT<td>$2</table>after";
    let want =
        "| MODEL | flash | pro\n| CONTEXT | 1M | 1M\n| MISS | OFF-PEAK | $0.15 | $0.66\n| MISS | PEAK | $0.3 | $1.32\n\
                | HIT | ANY | $1\n| OUT | ANY | $2\n\nafter";
    assert_eq!(text(page), want);
    assert_eq!(text("<table><tr><td><ul><li>a<li>b</ul><td><h3>c</h3></table>"), "| - a - b | c");
    // It can't be made to fill the memory.
    let many =
        format!("<table><tr>{}{}", "<td rowspan=200>some words in a cell".repeat(40), "<tr><td>x".repeat(300_000));
    assert!(text(&many).len() < 2 * many.len());
}

#[test]
fn what_is_around_the_main_part_is_kept_and_not_shown_first() {
    let main = "It can hold five. ".repeat(20);
    let (t, _) = read(&format!("<p>WITHDRAWN<main>{main}</main><footer>July 20, 2026</footer>"));
    assert_eq!((t.text.as_str(), t.rest.as_str()), (main.trim(), "WITHDRAWN\n\nJuly 20, 2026"));
}

#[test]
fn links_have_numbers_that_no_page_can_write() {
    let page = "⟦1⟧ <a href='../b?x=1&amp;y=2#z'>one</a>, <a href=#top>here</a> <a href=page>itself</a> <a href=/b?x=1&y=2>again</a> \
        <a href='http://c.example'>two</a> <a href='mailto:x@y.z'>mail</a> <a href=javascript:x()>run</a> <a href=//10.0.0.1/>in</a> \
        <a href=/empty></a><a href=/open>three";
    let (t, _) = read(page);
    let want = "[1] one⟦1⟧, here itself again⟦1⟧ two⟦2⟧ mail run in three⟦3⟧";
    assert_eq!(t.text, want);
    // The page may say what its links go on from.
    let mut links = Links::new(Address::parse("https://a.example/").unwrap(), vec!["https://b.example/x".into()]);
    let t = html("<base href=https://b.example/><a href=x>x</a><a href=y>y</a>", &mut links);
    assert_eq!(t.text, "x⟦1⟧y⟦2⟧");
    let mut links = Links::new(Address::parse("https://a.example/d/readme.md").unwrap(), Vec::new());
    let t = other("# T\n[x](y.md) and https://c.example/z.\u{202e}\n", &mut links);
    assert_eq!(
        (t.text.as_str(), t.labels.len()),
        ("# T\n[x](y.md) and https://c.example/z.", 2),
        "text stays as it is"
    );
}

#[test]
fn a_hostile_page_costs_little() {
    const N: usize = 1_000_000;
    for (what, page) in [
        ("deep", "<div>".repeat(N / 5)),
        ("deep and hidden", "<div hidden>".to_string() + &"<b>".repeat(N / 3)),
        ("brackets", "<".repeat(N)),
        ("one tag", "<a ".to_string() + &(0..N / 9).map(|i| format!("x{i}=1 ")).collect::<String>()),
        ("an open value", "<a href=\"".repeat(N / 9)),
        ("comments", "<!--".repeat(N / 4)),
        ("scripts", "<script>".repeat(N / 8)),
        ("signs", "&".repeat(N)),
        ("tables", "<table><tr><td>".repeat(N / 15)),
        ("lists", "<ul><li>x".repeat(N / 9)),
        ("across", "<b><i></b></i>".repeat(N / 14)),
        ("struck", "<s>".repeat(N / 7) + &"</s>".repeat(N / 7)),
        ("cells", "<td rowspan=200 colspan=20>word".repeat(N / 30)),
        ("rows", "<table><tr>".to_string() + &"<td rowspan=200>word".repeat(40) + &"<tr>".repeat(N / 4)),
        ("zeros", "\0".repeat(N)),
        ("no letters", "\u{fdd0}".repeat(N / 3)),
        ("links", (0..N / 20).map(|i| format!("<a href=/{i}>y</a>")).collect()),
        ("one line", "word ".repeat(N / 5)),
        ("lines", "word\n<br>".repeat(N / 9)),
    ] {
        let began = Instant::now();
        let (t, _) = read(&page);
        let shown = passages(&t.text, "word and links", 4000);
        outline(&t.text);
        // Without optimizing. A release is some ten times as fast.
        assert!(began.elapsed().as_secs() < 10, "{what}: {:?}", began.elapsed());
        assert!(shown.len() < 6000 && t.text.len() < 4 * N, "{what}: {} {}", shown.len(), t.text.len());
    }
}

#[test]
fn hostile_text_costs_little_too() {
    const N: usize = 1_000_000;
    let near = "https://a.example/".to_string();
    for (what, page) in [
        ("beginnings of links", "](".repeat(N / 2)),
        ("links", "](a)".repeat(N / 4)),
        ("open links", "[".repeat(N)),
        ("beginnings of addresses", "https://".repeat(N / 8)),
        ("addresses", ",https://a.example".repeat(N / 18)),
        ("brackets", near + &")".repeat(N)),
        ("one long word", "ü".repeat(N / 2)),
    ] {
        let began = Instant::now();
        let t = other(&page, &mut Links::new(Address::parse("https://a.example/").unwrap(), Vec::new()));
        passages(&t.text, "word and links", 4000);
        assert!(began.elapsed().as_secs() < 10, "{what}: {:?}", began.elapsed());
        assert!(t.labels.iter().map(|l| l.1.len()).sum::<usize>() < 5 * N, "{what}");
    }
}

#[test]
fn the_parts_that_fit_are_shown_with_their_lines() {
    let filler =
        |n: usize| format!("Some words about nothing in particular, number {n}, which goes on for quite a while.\n");
    let mut page: String = (0..400).map(filler).collect();
    page.insert_str(page.len() / 2, "## Columns\nThe default for SQLITE_MAX_COLUMN is 2000, but not for a sort.\n");
    let shown = passages(&page, "What is the default maximum number of a column?", 2000);
    let line = page.lines().position(|l| l.contains("SQLITE")).unwrap() + 1;
    assert!(
        shown.contains(&format!("{line}: The default for SQLITE_MAX_COLUMN is 2000, but not for a sort.")),
        "{shown}"
    );
    assert!(shown.len() <= 2000 && shown.contains("\n…\n"), "{shown}");
    assert_eq!(passages("a\n\nb", "x", 100), "1: a\n3: b", "a short one as a whole");
    let dense = "これは別のことについての文です。\n".repeat(300)
        + "M1のトランジスタ数は160億である。\n"
        + &"ほかの文です。\n".repeat(300);
    assert!(
        passages(&dense, "トランジスタ数はいくつですか", 1500).contains("160億"),
        "also where no space is between words"
    );
    let long = "x ".repeat(5000) + "needle here " + &"y ".repeat(5000);
    assert!(passages(&long, "needle", 1500).contains("needle here"), "also from the middle of a long line");
    let many: String = (0..90).map(|n| format!("## Part {n}\n### Point\n")).collect();
    let o = outline(&format!("# All\n```\n# no heading\n```\n{many}"));
    assert_eq!(o, "1: # All\n(180 more: grep -n '^#')");
}
