//! An implementation for Html5ever's sink trait, allowing us to parse HTML into a DOM.

use html5ever::ParseOpts;
use html5ever::tokenizer::{Doctype, DoctypeToken, TokenSink, TokenizerOpts};
use html5ever::tree_builder::TreeBuilderOpts;
use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell, RefMut};

use blitz_dom::node::Attribute;
use blitz_dom::{DocumentMutator, HtmlParserProvider, NodeId};
use html5ever::{
    QualName,
    tendril::{StrTendril, TendrilSink},
    tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeSink},
};

/// Convert an html5ever Attribute which uses tendril for its value to a blitz Attribute
/// which uses String.
fn html5ever_to_blitz_attr(attr: html5ever::Attribute) -> Attribute {
    Attribute {
        name: attr.name,
        value: attr.value.to_string(),
    }
}

#[derive(Copy, Clone, Default, Debug)]
pub struct HtmlProvider;

impl HtmlParserProvider for HtmlProvider {
    fn parse_inner_html<'m2, 'doc2>(
        &self,
        mutr: &'m2 mut DocumentMutator<'doc2>,
        element_id: NodeId,
        html: &str,
    ) {
        DocumentHtmlParser::parse_inner_html_into_mutator(mutr, element_id, html);
    }

    fn parse_document(
        &self,
        html: &str,
        config: blitz_dom::DocumentConfig,
    ) -> Box<dyn blitz_dom::Document> {
        if config.iframe_srcdoc {
            let mut doc = blitz_dom::BaseDocument::new(config);
            DocumentHtmlParser::parse_html(&mut doc.mutate(), html, true);
            return Box::new(blitz_dom::PlainDocument(doc));
        }
        Box::new(crate::HtmlDocument::from_markup(html, config))
    }
}

pub struct DocumentHtmlParser<'m, 'doc> {
    document_mutator: RefCell<&'m mut DocumentMutator<'doc>>,

    /// Errors that occurred during parsing.
    pub errors: RefCell<Vec<Cow<'static, str>>>,

    /// The document's quirks mode.
    pub quirks_mode: Cell<QuirksMode>,
    pub is_xml: bool,

    /// Whether this parses a fragment. Its controls get no form from the parser, as in browsers.
    is_fragment: bool,
}

impl<'m, 'doc> DocumentHtmlParser<'m, 'doc> {
    #[track_caller]
    /// Get a mutable borrow of the DocumentMutator
    fn mutr(&self) -> RefMut<'_, &'m mut DocumentMutator<'doc>> {
        self.document_mutator.borrow_mut()
    }
}

impl<'m, 'doc> DocumentHtmlParser<'m, 'doc> {
    pub fn new(mutr: &'m mut DocumentMutator<'doc>) -> DocumentHtmlParser<'m, 'doc> {
        DocumentHtmlParser {
            document_mutator: RefCell::new(mutr),
            errors: RefCell::new(Vec::new()),
            quirks_mode: Cell::new(QuirksMode::NoQuirks),
            is_xml: false,
            is_fragment: false,
        }
    }

    /// Detects documents without an XML or DOCTYPE declaration whose root `<html>` element
    /// declares the XHTML namespace (e.g. `<html xmlns="http://www.w3.org/1999/xhtml">`)
    fn root_element_has_xhtml_namespace(html: &str) -> bool {
        let rest = html.trim_start_matches('\u{feff}').trim_start();
        let Some(rest) = rest.strip_prefix("<html") else {
            return false;
        };
        let Some(tag_end) = rest.find('>') else {
            return false;
        };
        rest[..tag_end].contains("xmlns=\"http://www.w3.org/1999/xhtml\"")
            || rest[..tag_end].contains("xmlns='http://www.w3.org/1999/xhtml'")
    }

    /// Parse the input as HTML, without sniffing for XML/XHTML.
    ///
    /// Always uses the HTML parser regardless of DOCTYPE, `<?xml` prefix, or root
    /// `xmlns`. For XML (XHTML) documents use
    /// [`parse_xml_into_mutator`](Self::parse_xml_into_mutator), or use
    /// [`parse_markup_into_mutator`](Self::parse_markup_into_mutator) to sniff the
    /// content and choose between HTML and XML parsing automatically.
    pub fn parse_into_mutator<'a, 'd>(mutr: &'a mut DocumentMutator<'d>, html: &str) {
        Self::parse_html(mutr, html, false);
    }

    fn parse_html(mutr: &mut DocumentMutator<'_>, html: &str, iframe_srcdoc: bool) {
        // A document that already has content keeps its mode (setting it is refused), so
        // the tree has to be built in that mode too.
        let mode = mutr.doc.quirks_mode();
        let forced =
            (mutr.doc.has_quirks_override() || !mutr.doc.set_quirks_mode(mode)).then_some(mode);
        let sink = DocumentHtmlParser::new(mutr);
        let opts = ParseOpts {
            tokenizer: TokenizerOpts::default(),
            tree_builder: TreeBuilderOpts {
                exact_errors: false,
                scripting_enabled: false, // Enables parsing of <noscript> tags
                iframe_srcdoc,
                drop_doctype: true,
                quirks_mode: QuirksMode::NoQuirks,
            },
        };
        let parser = html5ever::parse_document(sink, opts);
        if let Some(mode) = forced {
            // TreeBuilderOpts only sets the *initial* mode. Consume the initial
            // insertion mode with a dropped doctype so that a real (or absent)
            // doctype cannot override how the builder handles <p><table>.
            let dt = Doctype {
                name: Some("html".into()),
                force_quirks: mode == blitz_dom::QuirksMode::Quirks,
                ..Default::default()
            };
            let _ = parser.tokenizer.sink.process_token(DoctypeToken(dt), 1);
        }
        parser.from_utf8().read_from(&mut html.as_bytes()).unwrap();
    }

    /// Parse the input as XML (XHTML), regardless of its content.
    ///
    /// Callers which know the document is XHTML from out-of-band information (a
    /// `Content-Type` header or an `.xht`/`.xhtml` file extension) should use this
    /// method rather than [`parse_markup_into_mutator`](Self::parse_markup_into_mutator),
    /// as content sniffing cannot detect all XHTML documents (e.g. ones with a plain
    /// `<!DOCTYPE html>` doctype).
    pub fn parse_xml_into_mutator<'a, 'd>(mutr: &'a mut DocumentMutator<'d>, xml: &str) {
        mutr.doc.set_quirks_mode(blitz_dom::QuirksMode::NoQuirks);
        let mut sink = DocumentHtmlParser::new(mutr);
        sink.is_xml = true;
        xml5ever::driver::parse_document(sink, Default::default())
            .from_utf8()
            .read_from(&mut xml.as_bytes())
            .unwrap();
    }

    /// Parse the input as HTML or XML (XHTML), sniffing the content to decide which
    /// parser to use.
    ///
    /// Callers which know the document type from out-of-band information should use
    /// [`parse_into_mutator`](Self::parse_into_mutator) or
    /// [`parse_xml_into_mutator`](Self::parse_xml_into_mutator) instead.
    pub fn parse_markup_into_mutator<'a, 'd>(mutr: &'a mut DocumentMutator<'d>, markup: &str) {
        let is_xhtml_doc = markup.starts_with("<?xml")
            || markup.starts_with("<!DOCTYPE") && {
                let first_line = markup.lines().next().unwrap();
                first_line.contains("XHTML") || first_line.contains("xhtml")
            }
            || Self::root_element_has_xhtml_namespace(markup);

        if is_xhtml_doc {
            Self::parse_xml_into_mutator(mutr, markup);
        } else {
            Self::parse_into_mutator(mutr, markup);
        }
    }

    pub fn parse_inner_html_into_mutator<'a, 'd>(
        mutr: &'a mut DocumentMutator<'d>,
        element_id: NodeId,
        html: &str,
    ) {
        let quirks_mode = match mutr.doc.quirks_mode() {
            blitz_dom::QuirksMode::Quirks => QuirksMode::Quirks,
            blitz_dom::QuirksMode::LimitedQuirks => QuirksMode::LimitedQuirks,
            blitz_dom::QuirksMode::NoQuirks => QuirksMode::NoQuirks,
        };
        let mut sink = DocumentHtmlParser::new(mutr);
        sink.is_fragment = true;

        let opts = ParseOpts {
            tokenizer: TokenizerOpts::default(),
            tree_builder: TreeBuilderOpts {
                exact_errors: false,
                scripting_enabled: false, // Enables parsing of <noscript> tags
                iframe_srcdoc: false,
                drop_doctype: true,
                quirks_mode,
            },
        };
        html5ever::driver::parse_fragment_for_element(sink, opts, element_id, false, None)
            .from_utf8()
            .read_from(&mut html.as_bytes())
            .unwrap();

        // html5ever creates a new fragment root node under the document node and parses the nodes into that fragment root.
        // So here we move the children of the fragment root to element_id and then drop the fragment root.
        let document_id = mutr.doc.root_node().id;
        let fragment_root_id = mutr.last_child_id(document_id).unwrap();
        let child_ids = mutr.child_ids(fragment_root_id);
        mutr.append_children(element_id, &child_ids);
        mutr.remove_and_drop_node(fragment_root_id);
    }
}

impl<'m, 'doc> TreeSink for DocumentHtmlParser<'m, 'doc> {
    type Output = ();

    // we use the ID of the nodes in the tree as the handle
    type Handle = NodeId;

    type ElemName<'a>
        = Ref<'a, QualName>
    where
        Self: 'a;

    fn finish(self) -> Self::Output {
        #[cfg(feature = "tracing")]
        for error in self.errors.borrow().iter() {
            tracing::error!("{error}");
        }

        if !self.is_fragment {
            self.mutr().doc.settle_parser_form_owners();
        }
    }

    fn associate_with_form(
        &self,
        target: &Self::Handle,
        form: &Self::Handle,
        _nodes: (&Self::Handle, Option<&Self::Handle>),
    ) {
        if !self.is_fragment {
            self.mutr().doc.set_parser_form_owner(*target, *form);
        }
    }

    fn parse_error(&self, msg: Cow<'static, str>) {
        self.errors.borrow_mut().push(msg);
    }

    fn get_document(&self) -> Self::Handle {
        self.document_mutator.borrow().doc.root_node().id
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        Ref::map(self.document_mutator.borrow(), |docm| {
            docm.element_name(*target)
                .expect("TreeSink::elem_name called on a node which is not an element!")
        })
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<html5ever::Attribute>,
        _flags: ElementFlags,
    ) -> Self::Handle {
        let attrs = attrs.into_iter().map(html5ever_to_blitz_attr).collect();
        self.mutr().create_element(name, attrs)
    }

    fn create_comment(&self, text: StrTendril) -> Self::Handle {
        self.mutr().create_comment_node(&text)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Self::Handle {
        self.mutr().create_comment_node("")
    }

    fn append(&self, parent_id: &Self::Handle, child: NodeOrText<Self::Handle>) {
        match child {
            NodeOrText::AppendNode(id) => self.mutr().append_children(*parent_id, &[id]),
            // If content to append is text, first attempt to append it to the last child of parent.
            // Else create a new text node and append it to the parent
            NodeOrText::AppendText(text) => {
                let last_child_id = self.mutr().last_child_id(*parent_id);
                let has_appended = if let Some(id) = last_child_id {
                    self.mutr().append_text_to_node(id, &text).is_ok()
                } else {
                    false
                };
                if !has_appended {
                    let new_child_id = self.mutr().create_text_node(&text);
                    self.mutr().append_children(*parent_id, &[new_child_id]);
                }
            }
        }
    }

    // Note: The tree builder promises we won't have a text node after the insertion point.
    // https://github.com/servo/html5ever/blob/main/rcdom/lib.rs#L338
    fn append_before_sibling(&self, sibling_id: &Self::Handle, new_node: NodeOrText<Self::Handle>) {
        match new_node {
            NodeOrText::AppendNode(id) => self.mutr().insert_nodes_before(*sibling_id, &[id]),
            // If content to append is text, first attempt to append it to the node before sibling_node
            // Else create a new text node and insert it before sibling_node
            NodeOrText::AppendText(text) => {
                let previous_sibling_id = self.mutr().previous_sibling_id(*sibling_id);
                let has_appended = if let Some(id) = previous_sibling_id {
                    self.mutr().append_text_to_node(id, &text).is_ok()
                } else {
                    false
                };
                if !has_appended {
                    let new_child_id = self.mutr().create_text_node(&text);
                    self.mutr()
                        .insert_nodes_before(*sibling_id, &[new_child_id]);
                }
            }
        };
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        if self.mutr().node_has_parent(*element) {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public_id: StrTendril,
        _system_id: StrTendril,
    ) {
        // Ignore. We don't care about the DOCTYPE for now.
    }

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        // Parse a template element's children into its (detached, inert)
        // "template contents" fragment node rather than into the element itself
        self.mutr().template_contents(*target)
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.quirks_mode.set(mode);
        // html5ever calls this before creating the first element, which can
        // itself have a style attribute. Waiting for finish() is too late.
        let mut mutr = self.mutr();
        if !self.is_xml && !mutr.doc.has_quirks_override() {
            mutr.doc.set_quirks_mode(match mode {
                QuirksMode::Quirks => blitz_dom::QuirksMode::Quirks,
                QuirksMode::LimitedQuirks => blitz_dom::QuirksMode::LimitedQuirks,
                QuirksMode::NoQuirks => blitz_dom::QuirksMode::NoQuirks,
            });
        }
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<html5ever::Attribute>) {
        let attrs = attrs.into_iter().map(html5ever_to_blitz_attr).collect();
        self.mutr().add_attrs_if_missing(*target, attrs);
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        self.mutr().remove_node(*target);
    }

    fn reparent_children(&self, old_parent_id: &Self::Handle, new_parent_id: &Self::Handle) {
        self.mutr()
            .reparent_children(*old_parent_id, *new_parent_id);
    }
}

#[test]
fn parses_some_html() {
    use blitz_dom::{BaseDocument, DocumentConfig};

    let html = "<!DOCTYPE html><html><body><h1>hello world</h1></body></html>";
    let mut doc = BaseDocument::new(DocumentConfig::default());
    let mut mutr = doc.mutate();
    let sink = DocumentHtmlParser::new(&mut mutr);

    html5ever::parse_document(sink, Default::default())
        .from_utf8()
        .read_from(&mut html.as_bytes())
        .unwrap();

    drop(mutr);
    doc.print_tree()

    // Now our tree should have some nodes in it
}

#[cfg(test)]
mod parser_form_owner_tests {
    use super::DocumentHtmlParser;
    use blitz_dom::{BaseDocument, DocumentConfig, NodeId, qual_name};

    fn parse(html: &str) -> BaseDocument {
        let mut doc = BaseDocument::new(DocumentConfig::default());
        DocumentHtmlParser::parse_into_mutator(&mut doc.mutate(), html);
        doc
    }

    fn id(doc: &BaseDocument, id: &str) -> NodeId {
        doc.get_element_by_id(id).unwrap()
    }

    /// The form that the parser gave to `a`, after `change`.
    fn owner_after(html: &str, change: impl FnOnce(&mut BaseDocument)) -> Option<NodeId> {
        let mut doc = parse(html);
        let control = id(&doc, "a");
        change(&mut doc);
        doc.parser_form_owner(control)
    }

    const TABLE: &str = "<table id=t><form id=f><tr id=r><td><input id=a></table>";
    const DIV: &str =
        "<section id=s><div id=v><form id=f></div><input id=a></form></section><p id=p></p>";

    #[test]
    fn records_only_forms_that_are_no_ancestor() {
        for html in [TABLE, DIV] {
            let doc = parse(html);
            assert_eq!(
                doc.parser_form_owner(id(&doc, "a")),
                Some(id(&doc, "f")),
                "{html}"
            );
            assert!(doc.owns_by_parser(id(&doc, "f")));
        }
        for html in [
            "<form id=f><p><input id=a></form>",
            "<table><form id=f></form><tr><td><input id=a></table>",
            "<table><form id=f><tr><td><input id=a form=f></table>",
            // The parser takes the control out of the tree once more.
            "<table><form id=f><tr><td><b><div><input id=a></b></table>",
        ] {
            assert_eq!(owner_after(html, |_| ()), None, "{html}");
        }
    }

    #[test]
    fn a_fragment_has_none() {
        let mut doc = parse("<div id=x></div>");
        let x = id(&doc, "x");
        doc.mutate().set_inner_html(x, "");
        DocumentHtmlParser::parse_inner_html_into_mutator(&mut doc.mutate(), x, TABLE);
        assert_eq!(doc.parser_form_owner(id(&doc, "a")), None);
    }

    #[test]
    fn lasts_until_the_two_are_in_different_trees() {
        let moved = |node: &'static str, to: &'static str| {
            owner_after(DIV, |doc| {
                let (node, to) = (id(doc, node), id(doc, to));
                doc.mutate().append_children(to, &[node]);
            })
        };
        assert!(moved("s", "p").is_some());
        assert!(moved("p", "s").is_some());
        assert!(moved("a", "s").is_none());
        assert!(moved("v", "s").is_none());

        let removed = |node: &'static str| {
            owner_after(DIV, |doc| {
                let node = id(doc, node);
                doc.mutate().remove_node(node);
            })
        };
        assert!(removed("s").is_some());
        assert!(removed("a").is_none());
        assert!(removed("f").is_none());

        for node in ["a", "f", "v", "s"] {
            let owner = owner_after(DIV, |doc| {
                let node = id(doc, node);
                doc.mutate().remove_and_drop_node(node);
            });
            assert_eq!(owner, None, "{node}");
        }
        let in_place = |node: &'static str| {
            owner_after(DIV, |doc| {
                let node = id(doc, node);
                doc.mutate().reinserted_in_place(node);
            })
        };
        assert!(in_place("s").is_some());
        assert!(in_place("a").is_none());
        let cleared = owner_after(DIV, |doc| {
            let section = id(doc, "s");
            doc.mutate().remove_and_drop_all_children(section);
        });
        assert_eq!(cleared, None);
    }

    #[test]
    fn a_form_attribute_ends_it() {
        let owner = owner_after(DIV, |doc| {
            let control = id(doc, "a");
            let mut mutr = doc.mutate();
            mutr.set_attribute(control, qual_name!("form"), "f");
            mutr.clear_attribute(control, qual_name!("form"));
        });
        assert_eq!(owner, None);

        let image = "<table><form id=f><tr><td><img id=a form=g></table>";
        let owner = owner_after(image, |doc| {
            let image = id(doc, "a");
            doc.mutate().set_attribute(image, qual_name!("form"), "h");
        });
        assert!(owner.is_some());
    }
}
