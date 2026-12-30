    use super::*;

    use crate::inherit::detect_cycles;

    use std::collections::{BTreeMap, HashMap};

    use std::path::Path;


    fn ctx<'a>() -> SemanticContext<'a> {
        SemanticContext::default()
    }


    fn node(file: &str, text: &str) -> ProfileNode {
        ProfileNode {
            id: parse(text, Format::Yaml, file).unwrap().value["id"].as_str().unwrap().to_string(),
            file: file.to_string(),
            value: parse(text, Format::Yaml, file).unwrap().value,
        }
    }

mod part1;
mod part2;
