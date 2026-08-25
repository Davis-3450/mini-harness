//! The harness on ESP32: NVS → WiFi STA → REPL over UART0 (std stdin/stdout).
//! With esp-idf-svc std builds, the serial console is native stdio:
//! the core AnsiRenderer works without adaptation.

mod http;

use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs};
use esp_idf_svc::wifi::{BlockingWifi, ClientConfiguration, Configuration, EspWifi};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::peripherals::Peripherals;
use log::error;

use minai_core::agent::Agent;
use minai_core::config::{ApprovalMode, Config, Timeouts};
use minai_core::http::HttpBackend;
use minai_core::tools::{core_tools, ToolRegistry};
use minai_core::ui::{AnsiRenderer, Screen};
use minai_core::{Error, Result};

const NVS_NS: &str = "app";

fn nvs_get_str(nvs: &EspNvs<'_>, key: &str) -> Option<String> {
    let mut buf = [0u8; 256];
    nvs.get_string(key, &mut buf).ok().flatten().map(String::from_utf8_lossy).map(|c| c.into_owned())
}

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let peripherals = Peripherals::take().unwrap();
    let sysloop = EspSystemEventLoop::take().unwrap();
    let nvs_store = EspDefaultNvsPartition::take().unwrap();
    let nvs = EspNvs::new(nvs_store.clone(), NVS_NS, true).unwrap();

    // ---- config from NVS ----
    let provider = nvs_get_str(&nvs, "provider").unwrap_or_else(|| "ollama".into());
    let model = nvs_get_str(&nvs, "model").unwrap_or_else(|| "qwen3.5:0.8b".into());
    let base_url = nvs_get_str(&nvs, "base_url");
    let api_key = nvs_get_str(&nvs, "api_key");

    let wifi_ssid = nvs_get_str(&nvs, "ssid");
    let wifi_pass = nvs_get_str(&nvs, "pass").unwrap_or_default();

    let Some(ssid) = wifi_ssid else {
        error!("no WiFi config: set NVS keys app/ssid and app/pass (or flash defaults)");
        anyhow::bail!("missing WiFi configuration in NVS");
    };

    // ---- harness config (core presets; base_url override for LAN) ----
    let mut cfg = Config::from_preset(&provider, Some(&model), api_key.as_deref())
        .unwrap_or_else(|_| Config::from_preset("custom", Some(&model), api_key.as_deref()).unwrap());
    if let Some(u) = base_url {
        cfg.base_url = u;
    }
    if cfg.base_url.is_empty() {
        error!("empty base_url in NVS ('base_url' key)");
        anyhow::bail!("base_url is required");
    }
    cfg.approval = ApprovalMode::Full; // no comfortable interactive keyboard over UART
    cfg.spin = false; // spinner over serial: off
    cfg.timeouts = Timeouts { connect_secs: 15, idle_read_secs: 60 };

    // ---- WiFi ----
    let wifi = EspWifi::new(peripherals.modem, sysloop.clone(), None)?;
    let mut wifi = BlockingWifi::wrap(wifi, sysloop).unwrap();
    wifi.set_configuration(&Configuration::Client(ClientConfiguration {
        ssid: ssid.clone().try_into().unwrap(),
        password: wifi_pass.clone().try_into().unwrap(),
        ..Default::default()
    }))?;
    wifi.start()?;
    wifi.connect()?;
    if !wifi.wait_for_netlog_up(core::time::Duration::from_secs(20), None) {
        anyhow::bail!("WiFi did not connect to '{ssid}'");
    }
    log::info!("WiFi OK");

    // ---- backend + agent + REPL ----
    let backend = http::EspHttpAdapter::new();

    let mut reg = ToolRegistry::new();
    core_tools::register_all(&mut reg);
    // fs tools excluded: no file sandbox on ESP v1

    let mut screen = AnsiRenderer::new(cfg.no_color, false);
    let mut agent = Agent::new(cfg, reg);

    agent.set_system_prompt(
        "You are running on an ESP32 microcontroller. Answer very briefly (UART 115200). \
         Do not use file tools (they do not exist here).",
    );

    repl_loop(&mut agent, &backend, &mut screen);
    Ok(())
}

fn repl_loop(agent: &mut Agent, backend: &dyn HttpBackend, screen: &mut dyn Screen) {
    screen.header(&minai_core::ui::HeaderInfo {
        name: env!("CARGO_PKG_NAME").into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: agent.cfg.provider.clone(),
        model: agent.cfg.model.clone(),
        cwd: "/".into(),
        approval: "full".into(),
    });
    loop {
        let Some(line) = screen.prompt_line() else { break };
        if line.trim().is_empty() {
            continue;
        }
        if line.trim() == "/reset" {
            agent.history.clear();
            continue;
        }
        let skills: Option<&minai_core::skills::SkillStore> = None;
        let mut ctx = minai_core::tools::ToolCtx {
            sandbox_root: None,
            http: Some(backend),
            skills,
            allow_shell: false,
        };
        match agent.run_turn(backend, screen, line.trim(), &mut ctx) {
            Ok(()) => {}
            Err(Error::Io(e)) => {
                // broken stdio (UART down): exit
                error!("fatal io: {e}");
                break;
            }
            Err(e) => screen.error(&e.to_string()),
        }
    }
}
