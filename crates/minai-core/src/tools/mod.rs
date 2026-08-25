//! Tool registry and execution context.

pub mod core_tools;
pub mod fs_net;
pub mod skill_tool;

use crate::http::HttpBackend;
use crate::skills::SkillStore;
use crate::types::ToolDef;
use crate::{Error, Result};
use std::collections::HashSet;
use std::path::Path;

/// What a tool may use from the platform.
pub struct ToolCtx<'a> {
    pub sandbox_root: Option<&'a Path>,
    pub http: Option<&'a dyn HttpBackend>,
    pub skills: Option<&'a dyn SkillStore>,
    pub allow_shell: bool,
}

pub trait Tool: Send {
    fn def(&self) -> &ToolDef;
    /// true if it mutates state (files, gpio, shell...) → subject to approval.
    fn side_effects(&self) -> bool {
        false
    }
    fn is_shell(&self) -> bool {
        false
    }
    /// `args_json` is the JSON string sent by the model. Returns text for the history.
    fn run(&mut self, args_json: &str, ctx: &mut ToolCtx) -> Result<String>;
}

pub struct ToolRegistry {
    tools: Vec<Box<dyn Tool>>,
    enabled: HashSet<String>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self { tools: Vec::new(), enabled: HashSet::new() }
    }

    pub fn register(&mut self, tool: Box<dyn Tool>) {
        self.enabled.insert(tool.def().name.clone());
        self.tools.push(tool);
    }

    pub fn names(&self) -> Vec<String> {
        self.tools.iter().map(|t| t.def().name.clone()).collect()
    }

    pub fn is_enabled(&self, name: &str) -> bool {
        self.enabled.contains(name)
    }

    pub fn set_enabled(&mut self, name: &str, on: bool) -> bool {
        if on {
            self.enabled.insert(name.to_string())
        } else {
            self.enabled.remove(name)
        }
    }

    pub fn defs(&self) -> Vec<ToolDef> {
        self.tools.iter().filter(|t| self.is_enabled(&t.def().name)).map(|t| t.def().clone()).collect()
    }

    pub fn find_mut(&mut self, name: &str) -> Option<&mut Box<dyn Tool>> {
        let enabled = self.enabled.contains(name);
        self.tools.iter_mut().find(|t| enabled && t.def().name == name)
    }

    pub fn side_effects_of(&self, name: &str) -> Option<bool> {
        self.tools.iter().find(|t| t.def().name == name).map(|t| t.side_effects())
    }

    pub fn is_shell(&self, name: &str) -> bool {
        self.tools.iter().find(|t| t.def().name == name).map(|t| t.is_shell()).unwrap_or(false)
    }

    pub fn execute(&mut self, name: &str, args_json: &str, ctx: &mut ToolCtx) -> Result<String> {
        let Some(tool) = self.find_mut(name) else {
            return Err(Error::Tool { name: name.into(), message: "unknown or disabled tool".into() });
        };
        tool.run(args_json, ctx).map_err(|e| match e {
            Error::Tool { message, .. } => Error::Tool { name: name.into(), message },
            other => Error::Tool { name: name.into(), message: other.to_string() },
        })
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Resolves `rel` inside the sandbox. For reads/listing the path must exist
/// (canonicalize resolves symlinks); for writes the parent is canonicalized.
/// Symlinks or `..` escaping the root → error.
pub fn resolve_sandboxed(root: &Path, rel: &str, must_exist_parent: bool) -> Result<std::path::PathBuf> {
    use std::path::PathBuf;
    let p = Path::new(rel);
    // reject explicit escapes before canonicalizing
    for comp in p.components() {
        if matches!(comp, std::path::Component::ParentDir) {
            return Err(Error::Tool { name: "sandbox".into(), message: "'..' not allowed".into() });
        }
    }
    let candidate = if p.is_absolute() { PathBuf::from(p) } else { root.join(p) };
    let canonical = if must_exist_parent || candidate.exists() {
        if candidate.exists() {
            candidate.canonicalize().map_err(|e| Error::Tool { name: "sandbox".into(), message: format!("invalid path: {e}") })?
        } else {
            let parent = candidate.parent().ok_or_else(|| Error::Tool { name: "sandbox".into(), message: "no parent".into() })?;
            let canon_parent = parent.canonicalize().map_err(|e| {
                Error::Tool { name: "sandbox".into(), message: format!("parent unreachable: {e}") }
            })?;
            return finish(root, canon_parent.join(candidate.file_name().unwrap_or_default()));
        }
    } else {
        return Err(Error::Tool { name: "sandbox".into(), message: "does not exist (create the directory first)".into() });
    };
    finish(root, canonical)
}

fn finish(root: &Path, canonical: std::path::PathBuf) -> Result<std::path::PathBuf> {
    let root_canon = root.canonicalize().map_err(|e| Error::Tool { name: "sandbox".into(), message: format!("invalid root: {e}") })?;
    if canonical.starts_with(&root_canon) {
        Ok(canonical)
    } else {
        Err(Error::Tool { name: "sandbox".into(), message: "escapes the sandbox".into() })
    }
}
