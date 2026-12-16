use std::path::Path;

pub struct Language {
    pub id: u64,
    pub dependencies: &'static str,
    pub receiver: &'static str,
    pub grammar: tree_sitter::Language,
    pub extensions: &'static [&'static str],
    pub functions: &'static [&'static str],
    pub blocks: &'static [&'static str],
    pub variables: &'static [&'static str],
    pub literals: &'static [&'static str],
    pub names: &'static [&'static str],
    pub ignored: &'static [&'static str],
    pub returns: &'static [&'static str],
    pub closures: &'static [&'static str],
}

fn php() -> Language {
    Language {
        id: 0,
        dependencies: "vendor",
        receiver: "$this",
        grammar: tree_sitter_php::LANGUAGE_PHP.into(),
        extensions: &["php"],
        functions: &["method_declaration", "function_definition"],
        blocks: &["compound_statement"],
        variables: &["variable_name"],
        literals: &[
            "string",
            "encapsed_string",
            "heredoc",
            "nowdoc",
            "integer",
            "float",
        ],
        names: &["name", "qualified_name"],
        ignored: &[
            "comment",
            "attribute_list",
            "php_tag",
            "text",
            "php_end_tag",
        ],
        returns: &["return_statement"],
        closures: &["anonymous_function"],
    }
}

pub fn all() -> Vec<Language> {
    vec![php()]
}

pub fn for_path<'a>(languages: &'a [Language], path: &Path) -> Option<&'a Language> {
    let extension = path.extension()?;
    languages
        .iter()
        .find(|language| language.extensions.iter().any(|known| extension == *known))
}
