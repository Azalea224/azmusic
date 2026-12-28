// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! XML from a device, read with limits.
//!
//! A device's description, the envelope of an answer and the list inside
//! it are all XML that anything on the network can send. So:
//!
//! - It is read by a streaming parser (`quick-xml`) that fetches nothing
//!   and knows no entity but the five XML itself defines and numbered
//!   characters. An `&` that begins none stands for itself. A document
//!   that declares a document type is not read at all: that is where
//!   entities of its own, and the addresses of others, would be declared,
//!   and nothing a media server sends has one.
//! - What is kept of it is a small tree, held to a depth, a number of
//!   elements and a length of text ([`Limits`]). The input has been held
//!   to a size before it gets here.
//! - A part that cannot be read does not spoil the rest. An element whose
//!   text is too long, or names an entity nobody declared, or goes deeper
//!   than the limit, or was still open where the document broke off, is
//!   marked ([`Element::sound`] is false for it and for what holds it);
//!   what was whole before it stays.
//!
//! Elements and attributes are known by their local names. The prefixes
//! are a device's to choose, and the specifications say to take any.

use quick_xml::Reader;
use quick_xml::escape::{resolve_xml_entity, unescape};
use quick_xml::events::{BytesStart, Event};

/// How much of a document is kept.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// How many elements deep it may go.
    pub(crate) depth: usize,
    /// How many elements are read. The rest is left unread.
    pub(crate) elements: usize,
    /// The most text one element may hold, and the longest value of an
    /// attribute, in bytes.
    pub(crate) text: usize,
}

/// The most attributes that are kept of one element.
const MOST_ATTRIBUTES: usize = 32;

/// One element, with what is inside it.
#[derive(Debug, Default)]
pub(crate) struct Element {
    /// Its name, without a prefix.
    pub(crate) name: String,
    attributes: Vec<(String, String)>,
    /// The text directly inside it, as it stood.
    pub(crate) text: String,
    pub(crate) children: Vec<Element>,
    /// Whether some of it could not be read.
    spoiled: bool,
}

impl Element {
    /// Whether all of it was read: the element and everything in it.
    pub(crate) fn sound(&self) -> bool {
        !self.spoiled && self.children.iter().all(Element::sound)
    }

    /// The value of an attribute.
    pub(crate) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    /// The children of a name.
    pub(crate) fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// The first child of a name.
    pub(crate) fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|child| child.name == name)
    }

    /// The text of the first child of a name, when that child was read
    /// whole. Trimmed, and `None` when nothing is left.
    pub(crate) fn text_of(&self, name: &str) -> Option<&str> {
        let child = self.child(name).filter(|child| child.sound())?;
        Some(child.text.trim()).filter(|text| !text.is_empty())
    }
}

/// What came of reading a document.
#[derive(Debug)]
pub(crate) struct Document {
    /// The outermost element. `None` when there is none, or when the
    /// document declares a document type.
    pub(crate) root: Option<Element>,
}

/// Reads a document. Nothing here fails: what could not be read is not
/// there, or is marked.
pub(crate) fn read(text: &str, limits: Limits) -> Document {
    let mut reader = Reader::from_str(text);
    // Some servers escape a list and not the titles and addresses in it.
    // The parser would end at the first `&` of one, and every row after it
    // would be gone.
    reader.config_mut().allow_dangling_amp = true;
    let mut open: Vec<Element> = Vec::new();
    let mut root = None;
    let mut read = 0_usize;
    // How deep the reader is inside an element that is not kept.
    let mut passing = 0_usize;
    // What cannot be read ends the reading; what was whole is kept.
    while let Ok(event) = reader.read_event() {
        match event {
            Event::DocType(_) => return Document { root: None },
            Event::Start(start) => {
                if passing > 0 {
                    passing += 1;
                } else if open.len() >= limits.depth {
                    spoil(&mut open);
                    passing = 1;
                } else if read >= limits.elements {
                    break;
                } else {
                    read += 1;
                    open.push(element(&start, limits));
                }
            }
            Event::Empty(start) => {
                if passing > 0 {
                    continue;
                }
                if open.len() >= limits.depth {
                    spoil(&mut open);
                } else if read >= limits.elements {
                    break;
                } else {
                    read += 1;
                    let whole = element(&start, limits);
                    match open.last_mut() {
                        Some(parent) => parent.children.push(whole),
                        None => {
                            root = Some(whole);
                            break;
                        }
                    }
                }
            }
            Event::End(_) => {
                if passing > 0 {
                    passing -= 1;
                    continue;
                }
                let Some(whole) = open.pop() else { break };
                match open.last_mut() {
                    Some(parent) => parent.children.push(whole),
                    None => {
                        root = Some(whole);
                        break;
                    }
                }
            }
            Event::Text(text) if passing == 0 => add(&mut open, &text.xml10_content(), limits),
            Event::CData(text) if passing == 0 => add(&mut open, &text.xml10_content(), limits),
            Event::GeneralRef(named) if passing == 0 => {
                let mut one = [0_u8; 4];
                match named.resolve_char_ref() {
                    Ok(Some(character)) => {
                        add(&mut open, character.encode_utf8(&mut one), limits);
                    }
                    Ok(None) => match resolve_xml_entity(&named) {
                        Some(known) => add(&mut open, known, limits),
                        // An entity nobody may declare here.
                        None => spoil(&mut open),
                    },
                    Err(_) => spoil(&mut open),
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    // What was still open was not read to its end.
    while let Some(mut unfinished) = open.pop() {
        unfinished.spoiled = true;
        match open.last_mut() {
            Some(parent) => parent.children.push(unfinished),
            None => root = Some(unfinished),
        }
    }
    Document { root }
}

/// An element as it opens: its name and its attributes.
fn element(start: &BytesStart<'_>, limits: Limits) -> Element {
    let mut element = Element {
        name: local(start.name().as_ref()).to_owned(),
        ..Element::default()
    };
    for attribute in start.attributes() {
        let Ok(attribute) = attribute else {
            element.spoiled = true;
            break;
        };
        let name = attribute.key.as_ref();
        if name == "xmlns" || name.starts_with("xmlns:") {
            continue;
        }
        if element.attributes.len() >= MOST_ATTRIBUTES {
            element.spoiled = true;
            break;
        }
        match unescape(&attribute.value) {
            Ok(value) if value.len() <= limits.text => {
                element
                    .attributes
                    .push((local(name).to_owned(), value.into_owned()));
            }
            _ => element.spoiled = true,
        }
    }
    element
}

/// A name without its prefix.
fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn spoil(open: &mut [Element]) {
    if let Some(innermost) = open.last_mut() {
        innermost.spoiled = true;
    }
}

/// Adds text to the innermost open element, up to the limit.
fn add(open: &mut [Element], text: &str, limits: Limits) {
    let Some(innermost) = open.last_mut() else {
        return;
    };
    if innermost.text.len() + text.len() > limits.text {
        innermost.spoiled = true;
    } else {
        innermost.text.push_str(text);
    }
}

/// Words from a device, made fit to show: one line, with nothing in it
/// that steers a terminal or turns the writing around, and at most
/// `most` characters long. Empty when nothing is left.
pub(crate) fn clean(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut length = 0;
    let mut gap = false;
    for character in text.chars() {
        if character.is_whitespace() || character.is_control() {
            gap = !out.is_empty();
            continue;
        }
        if steers(character) {
            continue;
        }
        if gap {
            if length + 1 >= most {
                break;
            }
            out.push(' ');
            length += 1;
            gap = false;
        }
        if length >= most {
            break;
        }
        out.push(character);
        length += 1;
    }
    out
}

/// Characters that are not seen and change how what follows is laid out.
fn steers(character: char) -> bool {
    matches!(
        character,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// Text made fit to stand in XML that is sent, as text or as the value of
/// an attribute.
pub(crate) fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Not allowed in XML at all, escaped or not.
            control if control.is_control() && !matches!(control, '\t' | '\n' | '\r') => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOMY: Limits = Limits {
        depth: 8,
        elements: 100,
        text: 64,
    };

    fn root(text: &str, limits: Limits) -> Element {
        read(text, limits).root.expect("a root")
    }

    #[test]
    fn a_document_is_read_by_local_names() {
        let doc = root(
            r#"<?xml version="1.0"?>
            <!-- said in passing -->
            <d:list xmlns:d="urn:x" xmlns="urn:y">
              <d:row id="1" d:kind="a &amp; b"><dc:title xmlns:dc="urn:z">One &lt;1&gt; &#38; &#x41;</dc:title></d:row>
              <row id="2"><title><![CDATA[Two <2> & more]]></title><empty/></row>
            </d:list>"#,
            ROOMY,
        );
        assert_eq!(doc.name, "list");
        assert!(doc.sound());
        let rows: Vec<_> = doc.all("row").collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].attribute("id"), Some("1"));
        assert_eq!(rows[0].attribute("kind"), Some("a & b"));
        assert_eq!(rows[0].attribute("xmlns"), None);
        assert_eq!(rows[0].text_of("title"), Some("One <1> & A"));
        assert_eq!(rows[1].text_of("title"), Some("Two <2> & more"));
        assert_eq!(rows[1].text_of("empty"), None);
        assert!(rows[1].child("empty").is_some());
    }

    #[test]
    fn a_document_with_a_document_type_is_not_read() {
        // Where a bomb would be declared, and a file or an address named.
        for text in [
            r#"<!DOCTYPE a [<!ENTITY x SYSTEM "file:///etc/passwd">]><a>&x;</a>"#,
            r#"<?xml version="1.0"?><!DOCTYPE a SYSTEM "http://192.168.1.9/a.dtd"><a/>"#,
            "<!DOCTYPE a [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;&a;&a;&a;&a;\">\
             <!ENTITY c \"&b;&b;&b;&b;&b;&b;&b;&b;\">]><a>&c;&c;&c;</a>",
        ] {
            assert!(read(text, ROOMY).root.is_none(), "{text}");
        }
    }

    #[test]
    fn an_entity_nobody_declared_spoils_its_element_and_no_other() {
        let doc = root(
            "<list><row><title>Fine</title></row><row><title>A &bomb; here</title></row>\
             <row><title>Also fine</title></row><row kind=\"&bomb;\"><title>No</title></row></list>",
            ROOMY,
        );
        let rows: Vec<_> = doc.all("row").collect();
        assert_eq!(
            rows.iter().map(|row| row.sound()).collect::<Vec<_>>(),
            [true, false, true, false]
        );
        assert_eq!(rows[1].text_of("title"), None);
        assert!(!doc.sound());
    }

    #[test]
    fn an_ampersand_that_was_not_escaped_stands_for_itself() {
        let doc = root(
            "<list><row><title>Salt & Rope &amp; Tar</title></row><row><title>R&B</title></row>\
             <row><title>&&</title></row><row><title>Last</title></row></list>",
            ROOMY,
        );
        assert!(doc.sound());
        let titles: Vec<_> = doc.all("row").map(|row| row.text_of("title")).collect();
        assert_eq!(
            titles,
            [
                Some("Salt & Rope & Tar"),
                Some("R&B"),
                Some("&&"),
                Some("Last")
            ]
        );
    }

    #[test]
    fn text_past_the_limit_spoils_its_element_and_no_other() {
        let long = "x".repeat(65);
        let doc = root(
            &format!(
                "<list><row><title>{long}</title></row><row><title>Short</title></row>\
                 <row id=\"{long}\"/></list>"
            ),
            ROOMY,
        );
        let rows: Vec<_> = doc.all("row").collect();
        assert_eq!(
            rows.iter().map(|row| row.sound()).collect::<Vec<_>>(),
            [false, true, false]
        );
        // Not even the part that fitted is kept past the limit.
        assert!(rows[0].child("title").expect("there").text.len() <= 64);
    }

    #[test]
    fn what_goes_too_deep_is_passed_over() {
        let limits = Limits { depth: 3, ..ROOMY };
        let deep = "<a>".repeat(5_000) + &"</a>".repeat(5_000);
        let doc = root(
            &format!(
                "<list><row><x>{deep}</x><title>Deep</title></row><row><title>Flat</title></row></list>"
            ),
            limits,
        );
        let rows: Vec<_> = doc.all("row").collect();
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].sound());
        assert!(rows[0].child("x").expect("there").children.is_empty());
        assert!(rows[1].sound());
        assert_eq!(rows[1].text_of("title"), Some("Flat"));
    }

    #[test]
    fn no_more_elements_are_read_than_the_limit() {
        let limits = Limits {
            elements: 10,
            ..ROOMY
        };
        let many = "<row><title>t</title></row>".repeat(1_000);
        let doc = root(&format!("<list>{many}</list>"), limits);
        // The list, four rows with their titles, and a fifth row begun.
        let rows: Vec<_> = doc.all("row").collect();
        assert_eq!(rows.len(), 5);
        assert!(rows[..4].iter().all(|row| row.sound()));
        assert!(!rows[4].sound());
        assert!(!doc.sound());
    }

    #[test]
    fn what_was_whole_before_a_break_is_kept() {
        for broken in [
            "<list><row><title>One</title></row><row><title>Tw",
            "<list><row><title>One</title></row><row><title>Two</wrong></row></list>",
            "<list><row><title>One</title></row><row <<<",
        ] {
            let doc = root(broken, ROOMY);
            let rows: Vec<_> = doc.all("row").collect();
            assert!(rows[0].sound(), "{broken}");
            assert_eq!(rows[0].text_of("title"), Some("One"));
            assert!(rows[1..].iter().all(|row| !row.sound()), "{broken}");
        }
        assert!(read("", ROOMY).root.is_none());
        assert!(read("not xml at all", ROOMY).root.is_none());
    }

    #[test]
    fn too_many_attributes_spoil_an_element() {
        let attributes: String = (0..40).map(|at| format!(" a{at}=\"v\"")).collect();
        let doc = root(
            &format!("<list><row{attributes}/><row a=\"v\"/></list>"),
            ROOMY,
        );
        let rows: Vec<_> = doc.all("row").collect();
        assert!(!rows[0].sound() && rows[1].sound());
    }

    #[test]
    fn words_are_made_fit_to_show() {
        assert_eq!(clean("  Kelp \t\r\n Forest  ", 100), "Kelp Forest");
        assert_eq!(
            clean("Kelp\u{0}\u{1b}[31m Forest\u{7}", 100),
            "Kelp [31m Forest"
        );
        assert_eq!(
            clean("\u{202E}tserof\u{2066} pleK\u{200B}", 100),
            "tserof pleK"
        );
        assert_eq!(clean("abcdef", 3), "abc");
        assert_eq!(clean("ab cdef", 3), "ab");
        assert_eq!(clean("ab cdef", 4), "ab c");
        assert_eq!(clean("\u{0} \n", 10), "");
        // Counted in characters, not bytes.
        assert_eq!(clean("ééééé", 3), "ééé");
    }

    #[test]
    fn what_is_sent_cannot_end_its_element() {
        assert_eq!(
            escaped("a<b>&\"c\"'d'\u{0}\u{8}\n"),
            "a&lt;b&gt;&amp;&quot;c&quot;&apos;d&apos;\n"
        );
    }
}
