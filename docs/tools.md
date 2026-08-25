# Tools

## Trait

```rust
pub trait Tool: Send {
    fn def(&self) -> &ToolDef;              // name + description + JSON Schema
    fn side_effects(&self) -> bool;         // needs approval depending on mode
    fn run(&mut self, args: &str, ctx: &mut ToolCtx) -> Result<String>;
}
```

`ToolCtx` injects what the platform provides:

```rust
pub struct ToolCtx {
    pub sandbox_root: Option<&Path>,        // None on ESP32 = fs tools unavailable
    pub http: Option<&dyn HttpBackend>,     // for http_get
    pub skills: Option<&dyn SkillStore>,
    pub allow_shell: bool,                  // explicit --allow-shell flag
}
```

## Catalog

### Portable (all platforms)

| Tool | Description | Side effects |
|---|---|---|
| `calc` | Built-in arithmetic evaluator (+ - * / % ^ parens), zero deps | no |
| `get_time` | Current UTC time ISO-8601 (no chrono) | no |
| `echo` | Returns its argument | no |
| `rand` | Random integer [min,max] (not cryptographic) | no |

### POSIX (`minai` binary)

| Tool | Description | Sandbox / limits |
|---|---|---|
| `read_file` | Reads a text file | jailed to canonicalized workdir, 256KB cap |
| `write_file` | Writes/creates a file | same sandbox; path must resolve inside |
| `list_dir` | Lists a directory | same sandbox |
| `http_get` | GET URL → text | 256KB cap, http/https only |
| `shell_exec` | Runs a command | **requires `--allow-shell`** + confirmation unless `--approval full` |

Sandbox: the requested path is resolved via `canonicalize()` and prefix-checked
against the workdir. Symlinks escaping it → rejected.

### ESP32 (`--features esp-tools`)

`gpio_read`, `gpio_write`, `adc_read`, `heap_stats`, `wifi_info`, `nvs_get`, `nvs_set`.

## Approvals (codex-style)

| Mode | read_file/list/http_get | write_file/gpio/nvs | shell_exec |
|---|---|---|---|
| `read-only` | free | **asks** `[y/n/a]` | **asks** (+ requires flag) |
| `auto` (default) | free | free (jailed anyway) | **asks** (+ requires flag) |
| `full` | free | free | free if flag present |

`a` = approve everything remaining this turn. Empty answer = `n`.

## Registry

Static array of factories per binary. No `inventory`, no lazy_static.
The system prompt lists enabled tool defs (`/tools on|off <name>` per session).
