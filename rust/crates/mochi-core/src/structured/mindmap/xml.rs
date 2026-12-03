use anyhow::{bail, ensure, Context, Result};
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesCData, BytesEnd, BytesPI, BytesStart, BytesText, Event};
use quick_xml::name::QName;
use quick_xml::{Reader, Writer, XmlVersion};

const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
const MAX_XML_DEPTH: usize = 256;

/// Ordered XML content. Keeping mixed content in one sequence preserves Freeplane extensions.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Element(Element),
    Text(String),
    CData(String),
    Comment(String),
    ProcessingInstruction(String),
}

/// A generic XML element used to retain unknown FreeMind/Freeplane content.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub name: String,
    /// Attributes stay in source order. Updating an existing attribute keeps its position.
    pub attributes: Vec<(String, String)>,
    /// Elements, text, comments, and CDATA stay in source order.
    pub content: Vec<Content>,
    empty_syntax: bool,
}

impl Element {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            attributes: Vec::new(),
            content: Vec::new(),
            empty_syntax: true,
        }
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find_map(|(key, value)| (key == name).then_some(value.as_str()))
    }

    pub fn set_attribute(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name = name.into();
        let value = value.into();
        if let Some((_, current)) = self.attributes.iter_mut().find(|(key, _)| key == &name) {
            *current = value;
        } else {
            self.attributes.push((name, value));
        }
    }

    pub fn remove_attribute(&mut self, name: &str) -> Option<String> {
        let index = self.attributes.iter().position(|(key, _)| key == name)?;
        Some(self.attributes.remove(index).1)
    }

    pub fn child_elements(&self) -> impl Iterator<Item = &Element> {
        self.content.iter().filter_map(|item| match item {
            Content::Element(element) => Some(element),
            _ => None,
        })
    }

    pub fn child_elements_named<'a>(
        &'a self,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Element> + 'a {
        self.child_elements()
            .filter(move |element| element.name == name)
    }

    pub(crate) fn push_content(&mut self, item: Content) {
        self.empty_syntax = false;
        match item {
            Content::Text(text) => {
                if let Some(Content::Text(previous)) = self.content.last_mut() {
                    previous.push_str(&text);
                } else {
                    self.content.push(Content::Text(text));
                }
            }
            other => self.content.push(other),
        }
    }
}

/// Parsed XML document. Its root is the `<map>` element.
#[derive(Debug, Clone, PartialEq)]
pub struct MindMapDocument {
    pub(crate) root: Element,
    before_root: Vec<Content>,
    after_root: Vec<Content>,
}

impl MindMapDocument {
    pub fn root(&self) -> &Element {
        &self.root
    }

    pub fn root_mut(&mut self) -> &mut Element {
        &mut self.root
    }

    /// Creates a standard map with one root node and a unique initial node ID.
    pub fn new(title: &str) -> Self {
        let mut map = Element::new("map");
        map.set_attribute("version", "1.0.1");

        let mut node = Element::new("node");
        node.set_attribute("TEXT", title);
        node.set_attribute("ID", "ID_1");
        map.push_content(Content::Element(node));

        Self {
            root: map,
            before_root: vec![Content::ProcessingInstruction(
                "xml version=\"1.0\" encoding=\"UTF-8\"".into(),
            )],
            after_root: Vec::new(),
        }
    }

    pub(crate) fn top_node(&self) -> Option<&Element> {
        self.root.child_elements_named("node").next()
    }

    pub(crate) fn top_node_mut(&mut self) -> Option<&mut Element> {
        self.root.content.iter_mut().find_map(|item| match item {
            Content::Element(element) if element.name == "node" => Some(element),
            _ => None,
        })
    }
}

/// Parses one FreeMind/Freeplane XML map while rejecting DTDs and excessive nesting.
pub fn parse(source: &str) -> Result<MindMapDocument> {
    ensure!(
        source.len() <= MAX_INPUT_BYTES,
        "mind map exceeds the 64 MiB limit"
    );

    let mut reader = Reader::from_str(source);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut before_root = Vec::new();
    let mut after_root = Vec::new();
    let mut declaration_seen = false;
    let mut prolog_content_seen = false;

    loop {
        let event = reader.read_event().context("reading mind map XML")?;
        match event {
            Event::Start(start) => {
                ensure!(
                    stack.len() < MAX_XML_DEPTH,
                    "mind map XML is nested too deeply"
                );
                if stack.is_empty() && root.is_some() {
                    bail!("XML contains more than one document element");
                }
                let mut element = element_from_start(&start, reader.decoder())?;
                element.empty_syntax = false;
                stack.push(element);
            }
            Event::Empty(start) => {
                let element = element_from_start(&start, reader.decoder())?;
                if let Some(parent) = stack.last_mut() {
                    parent.push_content(Content::Element(element));
                } else if root.is_none() {
                    root = Some(element);
                } else {
                    bail!("XML contains more than one document element");
                }
            }
            Event::End(_) => {
                let element = stack.pop().context("unexpected closing XML tag")?;
                if let Some(parent) = stack.last_mut() {
                    parent.push_content(Content::Element(element));
                } else if root.is_none() {
                    root = Some(element);
                } else {
                    bail!("XML contains more than one document element");
                }
            }
            Event::Text(text) => {
                let value = text.xml10_content()?.into_owned();
                if let Some(parent) = stack.last_mut() {
                    parent.push_content(Content::Text(value));
                } else if root.is_none() {
                    ensure!(value.trim().is_empty(), "text before the XML root element");
                    before_root.push(Content::Text(value));
                    prolog_content_seen = true;
                } else {
                    ensure!(value.trim().is_empty(), "text after the XML root element");
                    after_root.push(Content::Text(value));
                }
            }
            Event::GeneralRef(reference) => {
                ensure!(
                    !stack.is_empty(),
                    "XML entity references are only allowed inside the document element"
                );
                let value = if let Some(character) = reference.resolve_char_ref()? {
                    character.to_string()
                } else {
                    let name = reference.decode()?;
                    resolve_predefined_entity(&name)
                        .with_context(|| format!("unsupported XML entity &{name};"))?
                        .to_owned()
                };
                place_content(
                    Content::Text(value),
                    &mut stack,
                    &mut root,
                    &mut before_root,
                    &mut after_root,
                )?;
            }
            Event::CData(data) => {
                ensure!(
                    !stack.is_empty(),
                    "CDATA is only allowed inside the document element"
                );
                place_content(
                    Content::CData(data.xml10_content()?.into_owned()),
                    &mut stack,
                    &mut root,
                    &mut before_root,
                    &mut after_root,
                )?;
            }
            Event::Comment(comment) => {
                if stack.is_empty() && root.is_none() {
                    prolog_content_seen = true;
                }
                place_content(
                    Content::Comment(comment.decode()?.into_owned()),
                    &mut stack,
                    &mut root,
                    &mut before_root,
                    &mut after_root,
                )?;
            }
            Event::Decl(declaration) => {
                ensure!(
                    !declaration_seen && !prolog_content_seen && stack.is_empty() && root.is_none(),
                    "XML declaration must appear once, before all other document content"
                );
                declaration_seen = true;
                if let Some(encoding) = declaration.encoding() {
                    let encoding = encoding?;
                    let encoding = reader.decoder().decode(&encoding)?;
                    ensure!(
                        encoding.eq_ignore_ascii_case("UTF-8"),
                        "only UTF-8 XML declarations are supported"
                    );
                }
                ensure!(
                    declaration.version()?.as_ref() == b"1.0",
                    "only XML 1.0 is supported"
                );
                place_content(
                    Content::ProcessingInstruction(
                        reader.decoder().decode(declaration.as_ref())?.into_owned(),
                    ),
                    &mut stack,
                    &mut root,
                    &mut before_root,
                    &mut after_root,
                )?;
            }
            Event::PI(instruction) => {
                if stack.is_empty() && root.is_none() {
                    prolog_content_seen = true;
                }
                place_content(
                    Content::ProcessingInstruction(
                        reader.decoder().decode(instruction.as_ref())?.into_owned(),
                    ),
                    &mut stack,
                    &mut root,
                    &mut before_root,
                    &mut after_root,
                )?;
            }
            Event::DocType(_) => bail!("DOCTYPE declarations are not supported"),
            Event::Eof => break,
        }
    }

    ensure!(stack.is_empty(), "unclosed XML element");
    let root = root.context("XML document has no root element")?;
    validate_map_root(&root)?;

    Ok(MindMapDocument {
        root,
        before_root,
        after_root,
    })
}

fn element_from_start(
    start: &BytesStart<'_>,
    decoder: quick_xml::encoding::Decoder,
) -> Result<Element> {
    let name = decoder.decode(start.name().as_ref())?.into_owned();
    let mut element = Element::new(name);
    for attribute in start.attributes().with_checks(true) {
        let attribute = attribute.context("invalid XML attribute")?;
        let name = decoder.decode(attribute.key.as_ref())?.into_owned();
        let value = attribute
            .decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)?
            .into_owned();
        element.attributes.push((name, value));
    }
    Ok(element)
}

fn place_content(
    content: Content,
    stack: &mut [Element],
    root: &mut Option<Element>,
    before_root: &mut Vec<Content>,
    after_root: &mut Vec<Content>,
) -> Result<()> {
    if let Some(parent) = stack.last_mut() {
        parent.push_content(content);
    } else if root.is_none() {
        if let Content::Text(value) = &content {
            ensure!(value.trim().is_empty(), "text before the XML root element");
        }
        ensure!(
            !matches!(&content, Content::CData(_)),
            "CDATA is not allowed outside the XML root"
        );
        before_root.push(content);
    } else {
        if let Content::Text(value) = &content {
            ensure!(value.trim().is_empty(), "text after the XML root element");
        }
        ensure!(
            !matches!(&content, Content::CData(_)),
            "CDATA is not allowed outside the XML root"
        );
        after_root.push(content);
    }
    Ok(())
}

fn validate_map_root(root: &Element) -> Result<()> {
    ensure!(root.name == "map", "XML root element must be <map>");
    ensure!(
        root.attribute("version").is_some(),
        "<map> must have a version attribute"
    );
    let node_count = root.child_elements_named("node").count();
    ensure!(
        node_count == 1,
        "<map> must contain exactly one root <node>"
    );
    Ok(())
}

/// Serializes a map, retaining XML element/attribute order and mixed content.
pub fn serialize(document: &MindMapDocument) -> Result<String> {
    validate_map_root(&document.root)?;
    let mut writer = Writer::new(Vec::new());
    for content in &document.before_root {
        write_content(&mut writer, content)?;
    }
    write_element(&mut writer, &document.root)?;
    for content in &document.after_root {
        write_content(&mut writer, content)?;
    }
    let output = String::from_utf8(writer.into_inner()).context("serialized XML is not UTF-8")?;
    validate_serialized_xml(&output)?;
    Ok(output)
}

/// Builds a standard minimal map with one root node.
pub fn template(title: &str) -> String {
    let clean_title = title
        .chars()
        .map(valid_xml_char_or_replacement)
        .collect::<String>();
    serialize(&MindMapDocument::new(&clean_title)).expect("minimal mind map template is valid XML")
}

fn write_content(writer: &mut Writer<Vec<u8>>, content: &Content) -> Result<()> {
    match content {
        Content::Element(element) => write_element(writer, element)?,
        Content::Text(value) => writer.write_event(Event::Text(BytesText::new(value)))?,
        Content::CData(value) => writer.write_event(Event::CData(BytesCData::new(value)))?,
        Content::Comment(value) => {
            writer.write_event(Event::Comment(BytesText::from_escaped(value.as_str())))?
        }
        Content::ProcessingInstruction(value) => {
            writer.write_event(Event::PI(BytesPI::new(value.as_str())))?
        }
    }
    Ok(())
}

fn write_element(writer: &mut Writer<Vec<u8>>, element: &Element) -> Result<()> {
    let mut start = BytesStart::new(element.name.as_str());
    for (name, value) in &element.attributes {
        let escaped = quick_xml::escape::escape(value)
            .replace('\n', "&#10;")
            .replace('\r', "&#13;")
            .replace('\t', "&#9;");
        start.push_attribute(Attribute {
            key: QName(name.as_bytes()),
            value: std::borrow::Cow::Owned(escaped.into_bytes()),
        });
    }

    if element.content.is_empty() && element.empty_syntax {
        writer.write_event(Event::Empty(start))?;
    } else {
        writer.write_event(Event::Start(start))?;
        for content in &element.content {
            write_content(writer, content)?;
        }
        writer.write_event(Event::End(BytesEnd::new(element.name.as_str())))?;
    }
    Ok(())
}

fn validate_serialized_xml(source: &str) -> Result<()> {
    ensure!(
        source.len() <= MAX_INPUT_BYTES,
        "serialized mind map exceeds the 64 MiB limit"
    );
    let mut reader = Reader::from_str(source);
    let mut depth = 0usize;
    let mut root_seen = false;
    let mut root_closed = false;
    let mut declaration_seen = false;
    let mut prolog_content_seen = false;
    loop {
        match reader.read_event()? {
            Event::Start(start) => {
                for attribute in start.attributes().with_checks(true) {
                    attribute.context("invalid serialized XML attribute")?;
                }
                ensure!(
                    depth < MAX_XML_DEPTH,
                    "serialized mind map is nested too deeply"
                );
                if depth == 0 {
                    ensure!(!root_seen, "serialized XML has more than one root element");
                    root_seen = true;
                }
                depth += 1;
            }
            Event::Empty(start) => {
                for attribute in start.attributes().with_checks(true) {
                    attribute.context("invalid serialized XML attribute")?;
                }
                if depth == 0 {
                    ensure!(!root_seen, "serialized XML has more than one root element");
                    root_seen = true;
                    root_closed = true;
                }
            }
            Event::End(_) => {
                depth = depth
                    .checked_sub(1)
                    .context("unexpected serialized XML end tag")?;
                if depth == 0 {
                    root_closed = true;
                }
            }
            Event::Text(text) if depth == 0 => {
                let value = text.xml10_content()?;
                ensure!(value.trim().is_empty(), "text outside serialized XML root");
                if !root_seen {
                    prolog_content_seen = true;
                }
            }
            Event::CData(_) if depth == 0 => {
                bail!("CDATA is not allowed outside serialized XML root")
            }
            Event::GeneralRef(_) if depth == 0 => {
                bail!("entity references are not allowed outside serialized XML root")
            }
            Event::Decl(_) => {
                ensure!(
                    !declaration_seen && !prolog_content_seen && !root_seen,
                    "XML declaration must appear once at the beginning"
                );
                declaration_seen = true;
            }
            Event::Comment(_) | Event::PI(_) if depth == 0 && !root_seen => {
                prolog_content_seen = true;
            }
            Event::DocType(_) => bail!("DOCTYPE declarations are not supported"),
            Event::Eof => break,
            _ => {}
        }
    }
    ensure!(
        root_seen && root_closed && depth == 0,
        "serialized XML is incomplete"
    );
    Ok(())
}

fn valid_xml_char_or_replacement(character: char) -> char {
    if is_valid_xml_char(character) {
        character
    } else {
        '\u{fffd}'
    }
}

pub(crate) fn is_valid_xml_char(character: char) -> bool {
    matches!(character, '\u{9}' | '\u{a}' | '\u{d}')
        || ('\u{20}'..='\u{d7ff}').contains(&character)
        || ('\u{e000}'..='\u{fffd}').contains(&character)
        || ('\u{10000}'..='\u{10ffff}').contains(&character)
}

#[cfg(test)]
mod xml_tests {
    use super::*;

    #[test]
    fn entity_references_are_decoded_and_reserialized() {
        let source = r#"<map version="1.0.1"><node TEXT="Fish &amp; Chips" ID="ID_1"/></map>"#;
        let map = parse(source).unwrap();
        assert_eq!(
            map.top_node().unwrap().attribute("TEXT"),
            Some("Fish & Chips")
        );
        assert!(serialize(&map).unwrap().contains("Fish &amp; Chips"));
    }
}
