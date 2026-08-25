//! Skills: markdown with minimal frontmatter, embedded and filesystem stores.

use crate::{Error, Result};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct SkillMeta {
    pub name: String,
    pub description: String,
}

pub trait SkillStore: Send + Sync {
    fn list(&self) -> Vec<SkillMeta>;
    fn load(&self, name: &str) -> Option<String>;
}

/// Parses SKILL.md: frontmatter `---\nname: x\ndescription: y\n---` + body.
pub fn parse_skill_md(src: &str) -> Result<(SkillMeta, String)> {
    let mut meta = SkillMeta { name: String::new(), description: String::new() };
    let rest = src.trim_start();
    if let Some(rest) = rest.strip_prefix("---") {
        let end = rest.find("\n---").ok_or_else(|| Error::Config("unclosed frontmatter in skill".into()))?;
        let fm = &rest[..end];
        for line in fm.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let k = k.trim();
                let v = v.trim().to_string();
                match k {
                    "name" => meta.name = v,
                    "description" => meta.description = v,
                    _ => {}
                }
            }
        }
        let body = &rest[end + 4..];
        Ok((meta, body.trim().to_string()))
    } else {
        Err(Error::Config("skill without --- frontmatter".into()))
    }
}

/// Skills compiled into the binary: (SKILL.md content) pairs.
pub struct EmbeddedStore {
    pub entries: &'static [&'static str],
}

impl SkillStore for EmbeddedStore {
    fn list(&self) -> Vec<SkillMeta> {
        self.entries.iter().filter_map(|s| parse_skill_md(s).ok().map(|(m, _)| m)).collect()
    }
    fn load(&self, name: &str) -> Option<String> {
        self.entries
            .iter()
            .find_map(|s| parse_skill_md(s).ok().filter(|(m, _)| m.name == name).map(|(_, b)| b))
    }
}

/// Scans directories for `<dir>/*/SKILL.md`. First store holding the name wins.
pub struct FsStore {
    pub dirs: Vec<PathBuf>,
}

impl SkillStore for FsStore {
    fn list(&self) -> Vec<SkillMeta> {
        let mut out = Vec::new();
        for dir in &self.dirs {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            for entry in rd.flatten() {
                let f = entry.path().join("SKILL.md");
                if let Ok(src) = std::fs::read_to_string(&f) {
                    if let Ok((m, _)) = parse_skill_md(&src) {
                        if !out.iter().any(|x: &SkillMeta| x.name == m.name) {
                            out.push(m);
                        }
                    }
                }
            }
        }
        out
    }
    fn load(&self, name: &str) -> Option<String> {
        for dir in &self.dirs {
            let f = dir.join(name).join("SKILL.md");
            if let Ok(src) = std::fs::read_to_string(&f) {
                if let Ok((m, body)) = parse_skill_md(&src) {
                    if m.name == name {
                        return Some(body);
                    }
                }
            }
        }
        None
    }
}

/// Composes stores; order = priority (project > user > embedded).
pub struct CompositeStore {
    pub stores: Vec<Box<dyn SkillStore>>,
}

impl SkillStore for CompositeStore {
    fn list(&self) -> Vec<SkillMeta> {
        let mut out: Vec<SkillMeta> = Vec::new();
        for s in &self.stores {
            for m in s.list() {
                if !out.iter().any(|x| x.name == m.name) {
                    out.push(m);
                }
            }
        }
        out
    }
    fn load(&self, name: &str) -> Option<String> {
        self.stores.iter().find_map(|s| s.load(name))
    }
}

/// Substitutes $ARGUMENTS in the body.
pub fn expand_args(body: &str, args: &str) -> String {
    if args.is_empty() {
        body.replace("$ARGUMENTS", "")
    } else {
        body.replace("$ARGUMENTS", args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKILL: &str = "---\nname: test-skill\ndescription: does things\ncustom: ignored\n---\n\nBody with $ARGUMENTS here.\n";

    #[test]
    fn parses_frontmatter_and_body() {
        let (m, body) = parse_skill_md(SKILL).unwrap();
        assert_eq!(m.name, "test-skill");
        assert_eq!(m.description, "does things");
        assert_eq!(body, "Body with $ARGUMENTS here.");
    }

    #[test]
    fn rejects_no_frontmatter() {
        assert!(parse_skill_md("plain text").is_err());
        assert!(parse_skill_md("---\nname: x").is_err());
    }

    #[test]
    fn embedded_store_roundtrip() {
        let s = EmbeddedStore { entries: &[SKILL] };
        assert_eq!(s.list().len(), 1);
        assert_eq!(s.load("test-skill").unwrap(), "Body with $ARGUMENTS here.");
        assert!(s.load("nope").is_none());
    }

    #[test]
    fn composite_priority_first_wins() {
        struct Fixed(&'static str, &'static str);
        impl SkillStore for Fixed {
            fn list(&self) -> Vec<SkillMeta> {
                vec![SkillMeta { name: self.0.into(), description: "".into() }]
            }
            fn load(&self, n: &str) -> Option<String> {
                (n == self.0).then(|| self.1.to_string())
            }
        }
        let c = CompositeStore {
            stores: vec![Box::new(Fixed("x", "first")), Box::new(Fixed("x", "second"))],
        };
        assert_eq!(c.load("x").unwrap(), "first");
        assert_eq!(c.list().len(), 1);
    }

    #[test]
    fn expands_arguments() {
        assert_eq!(expand_args("hello $ARGUMENTS!", "world"), "hello world!");
        assert_eq!(expand_args("hello $ARGUMENTS!", ""), "hello !");
    }
}
