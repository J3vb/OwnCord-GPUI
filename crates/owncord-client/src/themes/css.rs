//! A theme as a `.css` file: how the current client writes, shares and
//! imports one. Only the colours this app draws with are read, from the
//! rules for the whole page; everything else in the file is left out, so a
//! theme can never load or run anything.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};

use super::THEME_COLORS;

type Colors = BTreeMap<String, String>;

/// The colours of the theme in `css`, by name without the leading `--`. A
/// later one wins, as on a page.
pub(super) fn read(css: &str) -> Colors {
    let mut input = Parser::new(css);
    let mut out = Colors::new();
    for colors in StyleSheetParser::new(&mut input, &mut Sheet).flatten() {
        out.extend(colors);
    }
    out
}

/// `colors` as a file the current client imports.
pub(super) fn write<'a>(name: &str, colors: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    // A name can hold what would end the comment.
    let mut out = format!("/* {} */\n:root {{\n", name.replace("*/", "* /"));
    for (key, value) in colors {
        let _ = writeln!(out, "  --{key}: {value};");
    }
    out.push_str("}\n");
    out
}

/// One colour as `#rrggbb`, or `#rrggbbaa` when it lets something through.
fn color(input: &mut Parser<'_>) -> Option<String> {
    use cssparser_color::{Color, hsl_to_rgb};
    let (r, g, b, alpha) = match Color::parse(input).ok()? {
        Color::Rgba(c) => (c.red, c.green, c.blue, c.alpha),
        Color::Hsl(c) => {
            // An angle too big for its number has no place on the circle.
            let hue = c.hue.map(|h| h / 360.).filter(|h| (0. ..=1.).contains(h));
            let part = |v: Option<f32>| v.unwrap_or(0.).clamp(0., 1.);
            let (r, g, b) = hsl_to_rgb(hue.unwrap_or(0.), part(c.saturation), part(c.lightness));
            (byte(r), byte(g), byte(b), c.alpha.unwrap_or(0.))
        }
        _ => return None,
    };
    let mut out = format!("#{r:02x}{g:02x}{b:02x}");
    // What rounds to a full byte reads back as a colour without one.
    let alpha = byte(alpha);
    if alpha < u8::MAX {
        let _ = write!(out, "{alpha:02x}");
    }
    Some(out)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a byte"
)]
fn byte(v: f32) -> u8 {
    (v.clamp(0., 1.) * 255.).round() as u8
}

/// The rules of a file.
struct Sheet;

impl<'i> QualifiedRuleParser<'i> for Sheet {
    /// Whether the rule is for the whole page.
    type Prelude = bool;
    type QualifiedRule = Colors;
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<bool, ParseError<()>> {
        let mut page = true;
        let mut colon = false;
        while let Ok(token) = input.next() {
            match token {
                Token::Comma => {}
                Token::Colon if !colon => {
                    colon = true;
                    continue;
                }
                Token::Ident(name) if colon => page &= name.eq_ignore_ascii_case("root"),
                Token::Ident(name) => {
                    page &= ["html", "body"]
                        .iter()
                        .any(|n| name.eq_ignore_ascii_case(n));
                }
                _ => page = false,
            }
            colon = false;
        }
        Ok(page)
    }

    fn parse_block(
        &mut self,
        page: bool,
        _: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Colors, ParseError<()>> {
        if !page {
            return Ok(Colors::new());
        }
        Ok(RuleBodyParser::new(input, &mut Body)
            .filter_map(Result::ok)
            .flatten()
            .collect())
    }
}

impl AtRuleParser<'_> for Sheet {
    type Prelude = ();
    type AtRule = Colors;
    type Error = ();
}

/// The lines of one rule.
struct Body;

impl<'i> DeclarationParser<'i> for Body {
    type Declaration = Option<(String, String)>;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _: &ParserState,
    ) -> Result<Self::Declaration, ParseError<()>> {
        let known = name
            .strip_prefix("--")
            .filter(|n| THEME_COLORS.contains(n))
            .map(str::to_owned);
        let value = known.and_then(|name| Some((name, color(input)?)));
        let _ = input.try_parse(cssparser::parse_important);
        if value.is_none() {
            while input.next().is_ok() {}
        }
        Ok(value)
    }
}

impl AtRuleParser<'_> for Body {
    type Prelude = ();
    type AtRule = Option<(String, String)>;
    type Error = ();
}

impl QualifiedRuleParser<'_> for Body {
    type Prelude = ();
    type QualifiedRule = Option<(String, String)>;
    type Error = ();
}

impl RuleBodyItemParser<'_, Option<(String, String)>, ()> for Body {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_colours_of_the_page_and_nothing_else() {
        let got = read(
            r#"
            @import url("https://example.org/a.css");
            /* --accent: #000000; */
            :root {
                --bg-primary: #1D1A26; --bg-input: rgb(42, 37, 54) !important;
                --border: rgba(255, 255, 255, .5); --text-link: hsl(0 100% 50%);
                --text-muted: white; --font-body: "Inter"; color: red;
                --bg-hover: url(https://example.org/a.png); --bg-active: var(--accent);
            }
            .chat-area { --bg-primary: #ffffff; background: url(a.png); }
            @media (min-width: 1px) { :root { --accent: #ffffff; } }
            html, body { --accent: #e58fd0 }
            "#,
        );
        let want = [
            ("accent", "#e58fd0"),
            ("bg-input", "#2a2536"),
            ("bg-primary", "#1d1a26"),
            ("border", "#ffffff80"),
            ("text-link", "#ff0000"),
            ("text-muted", "#ffffff"),
        ];
        let got: Vec<(&str, &str)> = got.iter().map(|(k, v)| (&**k, &**v)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn a_broken_or_foreign_file_gives_what_it_can() {
        assert!(read("").is_empty());
        assert!(read("not css at all {{{ ]").is_empty());
        assert!(read("{\"--accent\": \"#fff\"}").is_empty());
        let cut = read(":root { --accent: #fff; --bg-primary: #1");
        assert_eq!(cut.get("accent").map(String::as_str), Some("#ffffff"));
        assert_eq!(cut.len(), 1);
    }

    #[test]
    fn a_written_file_reads_back() {
        let colors = [("accent", "#e58fd0"), ("border", "#ffffff14")];
        let css = write("Plum */ :root { --accent: #000 }", colors.into_iter());
        let back = read(&css);
        let back: Vec<(&str, &str)> = back.iter().map(|(k, v)| (&**k, &**v)).collect();
        assert_eq!(back, colors);
    }

    #[test]
    fn a_colour_that_is_almost_solid_is_kept_as_a_solid_one() {
        let css = ":root { --accent: rgb(200 210 220 / 99.9%); --border: rgb(0 0 0 / 99%); }";
        let got = read(css);
        let part = |name: &str| got.get(name).map(String::as_str);
        assert_eq!(part("accent"), Some("#c8d2dc"));
        assert_eq!(part("border"), Some("#000000fc"));
        let colors = got.iter().map(|(k, v)| (&**k, &**v));
        assert_eq!(read(&write("Night", colors)), got);
    }

    #[test]
    fn an_angle_too_big_for_its_number_counts_as_none() {
        for digits in [20, 38, 60] {
            let angle = "9".repeat(digits);
            let css = format!(":root {{ --accent: hsl({angle}, 100%, 50%); }}");
            assert_eq!(read(&css).len(), 1, "{digits}");
        }
        let far = "9".repeat(60);
        let css = format!(":root {{ --accent: hsl({far}, 100%, 50%); }}");
        let got = read(&css);
        assert_eq!(got.get("accent").map(String::as_str), Some("#ff0000"));
    }
}
