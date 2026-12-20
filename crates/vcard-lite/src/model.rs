//! The card, property and parameter types.

/// One vCard: its properties in file order, without the `BEGIN`/`END` lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VCard {
    /// All properties, including `VERSION` when the source had one.
    pub properties: Vec<Property>,
}

/// One content line such as `item1.TEL;TYPE=CELL:+49 30 555-0101`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Property {
    /// The group prefix (`item1` in `item1.TEL`), case kept as read.
    pub group: Option<String>,
    /// The property name, upper-cased.
    pub name: String,
    /// The parameters in file order.
    pub params: Vec<Param>,
    /// The raw value, still escaped (`\,`, `\;`, `\n` …), always UTF-8.
    pub value: String,
}

/// One parameter: `TYPE=CELL,VOICE`, or a vCard 2.1 bare parameter like `HOME` (no values).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Param {
    /// The parameter name, upper-cased. For a bare 2.1 parameter this is the bare word.
    pub name: String,
    /// The values, unquoted; empty for a bare parameter.
    pub values: Vec<String>,
}

impl VCard {
    /// An empty card.
    pub fn new() -> Self {
        Self::default()
    }

    /// The first property with this name (case-insensitive), ignoring groups.
    pub fn get(&self, name: &str) -> Option<&Property> {
        self.properties
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Every property with this name (case-insensitive), in file order.
    pub fn get_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Property> + 'a {
        self.properties
            .iter()
            .filter(move |p| p.name.eq_ignore_ascii_case(name))
    }

    /// Every property in the given group (case-insensitive), e.g. the `TEL` and
    /// `X-ABLabel` lines of Apple's `item1`.
    pub fn group<'a>(&'a self, group: &'a str) -> impl Iterator<Item = &'a Property> + 'a {
        self.properties.iter().filter(move |p| {
            p.group
                .as_deref()
                .is_some_and(|g| g.eq_ignore_ascii_case(group))
        })
    }

    /// Appends a property.
    pub fn push(&mut self, property: Property) {
        self.properties.push(property);
    }
}

impl Property {
    /// A property without group or parameters. `value` must already be escaped.
    pub fn new(name: &str, value: impl Into<String>) -> Self {
        Self {
            group: None,
            name: name.to_ascii_uppercase(),
            params: Vec::new(),
            value: value.into(),
        }
    }

    /// Builder: sets the group.
    pub fn with_group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Builder: appends a parameter.
    pub fn with_param(mut self, name: &str, values: &[&str]) -> Self {
        self.params.push(Param::new(name, values));
        self
    }

    /// The first parameter with this name (case-insensitive).
    pub fn param(&self, name: &str) -> Option<&Param> {
        self.params
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Every value of every parameter with this name, with comma lists split
    /// (`TYPE=a,b`, `TYPE="a,b"` and repeated `TYPE=` all count).
    pub fn param_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.params
            .iter()
            .filter(move |p| p.name.eq_ignore_ascii_case(name))
            .flat_map(|p| p.values.iter())
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    /// Whether the property has this type, case-insensitive: `TYPE=CELL`,
    /// `TYPE=cell,voice`, `TYPE="voice,cell"`, repeated `TYPE=` parameters and
    /// vCard 2.1 bare parameters (`TEL;CELL;VOICE`) all count.
    pub fn has_type(&self, kind: &str) -> bool {
        self.param_values("TYPE")
            .any(|v| v.eq_ignore_ascii_case(kind))
            || self
                .params
                .iter()
                .any(|p| p.values.is_empty() && p.name.eq_ignore_ascii_case(kind))
    }

    /// The value with text escapes resolved (see [`crate::unescape_text`]).
    pub fn text(&self) -> String {
        crate::unescape_text(&self.value)
    }
}

impl Param {
    /// A parameter; the name is upper-cased.
    pub fn new(name: &str, values: &[&str]) -> Self {
        Self {
            name: name.to_ascii_uppercase(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tel(params: Vec<Param>) -> Property {
        Property {
            group: None,
            name: "TEL".into(),
            params,
            value: "1".into(),
        }
    }

    #[test]
    fn has_type_variants() {
        let cases: &[(Vec<Param>, &str, bool)] = &[
            (vec![Param::new("TYPE", &["CELL"])], "cell", true),
            (vec![Param::new("TYPE", &["cell", "voice"])], "VOICE", true),
            (vec![Param::new("TYPE", &["voice,cell"])], "CELL", true),
            (
                vec![Param::new("TYPE", &["HOME"]), Param::new("TYPE", &["pref"])],
                "PREF",
                true,
            ),
            (
                vec![Param::new("HOME", &[]), Param::new("VOICE", &[])],
                "voice",
                true,
            ),
            (vec![Param::new("TYPE", &["HOME"])], "CELL", false),
            (vec![Param::new("X-CELL", &["1"])], "CELL", false),
            (vec![], "CELL", false),
        ];
        for (params, kind, expected) in cases {
            assert_eq!(
                tel(params.clone()).has_type(kind),
                *expected,
                "{params:?} {kind}"
            );
        }
    }

    #[test]
    fn accessors() {
        let mut card = VCard::new();
        card.push(Property::new("fn", "A"));
        card.push(Property::new("TEL", "1").with_group("item1"));
        card.push(Property::new("X-ABLabel", "x").with_group("item1"));
        card.push(Property::new("TEL", "2"));
        assert_eq!(card.get("FN").map(|p| p.name.as_str()), Some("FN"));
        assert_eq!(card.get_all("tel").count(), 2);
        assert_eq!(card.group("ITEM1").count(), 2);
        assert!(card.get("EMAIL").is_none());
    }
}
