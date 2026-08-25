# Skills

## What a skill is

A folder with `SKILL.md`:

```markdown
---
name: commit-helper
description: Generates conventional commits from git status/diff
---
Analyze changes with shell_exec `git diff --stat`, propose a message
Conventional Commits ≤50 chars. $ARGUMENTS
```

Minimal frontmatter (`name`, `description`), own ~80-line parser,
**no serde_yaml**. The body is plain instructive markdown (v1, no scripts).

## Dual invocation path

1. **Model-initiated**: the system prompt lists only `name + description`
   (progressive disclosure). When the model decides it needs one, it calls the
   tool `load_skill(name)` which returns the full body.
2. **User-initiated**: `/skill <name> [args]` injects the body with
   `$ARGUMENTS` expanded directly into the history as a context message.

## Storage

| Platform | Source | Priority |
|---|---|---|
| All | Embedded in the binary (`include_str!`, feature `builtin-skills`) | 3 |
| POSIX | `~/.config/<name>/skills/*/SKILL.md` | 2 |
| POSIX | `.<name>/skills/` in the project | **1 (wins)** |

```rust
pub trait SkillStore {
    fn list(&self) -> Vec<SkillMeta>;        // name + description
    fn load(&self, name: &str) -> Option<String>;
}
```

Composed implementations: `FsStore` over `EmbeddedStore`.
On ESP32 embedded only (no FS required); LittleFS optional later.

## Security

A skill only injects instructions. If the model decides to run tools,
they go through normal approval/sandbox — a skill never elevates permissions.

The `<name>` dot-dirs derive from the CLI package name (`[package].name` in
`bins/minai/Cargo.toml`), so renaming the project keeps skills/sessions/config
paths consistent automatically.
