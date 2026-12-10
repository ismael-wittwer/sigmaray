//! `sigmaray keys ...`: bring-your-own-key cloud providers.

use std::io::{IsTerminal, Read};

use clap::{Arg, ArgMatches, Command};
use serde_json::json;
use sigmaray_ai::{CloudProviders, KeySource, KeyStore};
use sigmaray_core::{Error, Result};
use sigmaray_sdk::ProviderHub;

use crate::{Global, print_json};

pub fn command() -> Command {
    let provider = || Arg::new("provider").required(true).value_name("PROVIDER");
    Command::new("keys")
        .about("Manage API keys for BYOK cloud AI providers (stored in the OS keychain)")
        .subcommand_required(true)
        .subcommand(Command::new("list").about("Providers, where their key comes from and the estimated cost per image"))
        .subcommand(
            Command::new("set")
                .about("Store a provider's API key in the OS keychain")
                .arg(provider())
                .arg(Arg::new("key").long("key").value_name("KEY").help("The key (default: read from stdin, which keeps it out of shell history)")),
        )
        .subcommand(Command::new("remove").about("Delete a stored key").arg(provider()))
        .subcommand(Command::new("dir").about("Folder for declarative provider manifests (<id>.toml)"))
}

fn mask(key: &str) -> String {
    let n = key.chars().count();
    if n <= 12 {
        return "*".repeat(n.min(8));
    }
    let head: String = key.chars().take(3).collect();
    let tail: String = key.chars().skip(n - 4).collect();
    format!("{head}...{tail}")
}

pub fn run(g: &Global, m: &ArgMatches) -> Result<()> {
    let hub = CloudProviders::from_env();
    match m.subcommand() {
        Some(("list", _)) => {
            let rows: Vec<serde_json::Value> = hub
                .list_providers()
                .into_iter()
                .map(|p| {
                    let key = hub.keys().get(&p.id);
                    json!({
                        "id": p.id,
                        "name": p.name,
                        "default_model": p.default_model,
                        "env_var": p.env_var,
                        "has_key": key.is_some(),
                        "source": key.as_ref().map(|(_, s)| *s),
                        "key": key.as_ref().map(|(k, _)| mask(k)),
                        "estimated_cost_usd": p.estimated_cost_usd,
                        "homepage": p.homepage,
                    })
                })
                .collect();
            if g.json {
                print_json(&json!({ "providers": rows, "manifest_errors": hub.errors }));
                return Ok(());
            }
            let w = rows.iter().map(|r| r["id"].as_str().unwrap_or("").len()).max().unwrap_or(8).max(8);
            println!("{:<w$}  {:<16} {:<10} {:<9} DEFAULT MODEL", "PROVIDER", "KEY", "SOURCE", "~USD/IMG");
            for r in &rows {
                let cost = r["estimated_cost_usd"].as_f64().map(|c| format!("{c:.3}")).unwrap_or_else(|| "-".into());
                println!(
                    "{:<w$}  {:<16} {:<10} {:<9} {}",
                    r["id"].as_str().unwrap_or(""),
                    r["key"].as_str().unwrap_or("-"),
                    r["source"].as_str().unwrap_or("-"),
                    cost,
                    r["default_model"].as_str().unwrap_or("")
                );
            }
            for e in &hub.errors {
                eprintln!("warning: {e}");
            }
            if !g.quiet {
                println!("\nSet a key with `sigmaray keys set <provider>` or the provider's env var (e.g. {}).", KeyStore::env_var("openai"));
            }
            Ok(())
        }
        Some(("set", s)) => {
            let id = s.get_one::<String>("provider").unwrap();
            if hub.get(id).is_none() {
                let known: Vec<String> = hub.list_providers().into_iter().map(|p| p.id).collect();
                return Err(Error::NotFound(format!("unknown provider '{id}' (known: {})", known.join(", "))));
            }
            let key = match s.get_one::<String>("key") {
                Some(k) => k.clone(),
                None => {
                    let mut k = String::new();
                    if std::io::stdin().is_terminal() {
                        eprint!("API key for {id}: ");
                        std::io::stdin().read_line(&mut k)?;
                    } else {
                        std::io::stdin().read_to_string(&mut k)?;
                    }
                    k.lines().next().unwrap_or("").to_string()
                }
            };
            hub.keys().set(id, &key)?;
            let shadowed = hub.keys().source(id) == Some(KeySource::Env);
            if g.json {
                print_json(&json!({ "ok": true, "provider": id, "key": mask(key.trim()), "shadowed_by_env": shadowed }));
            } else if !g.quiet {
                println!("stored the {id} key in the OS keychain");
                if shadowed {
                    println!("note: {} is set and takes precedence", KeyStore::env_var(id));
                }
            }
            Ok(())
        }
        Some(("remove", s)) => {
            let id = s.get_one::<String>("provider").unwrap();
            let removed = hub.keys().remove(id)?;
            if g.json {
                print_json(&json!({ "ok": true, "provider": id, "removed": removed }));
            } else if !g.quiet {
                println!("{}", if removed { format!("removed the {id} key") } else { format!("no stored key for {id}") });
            }
            Ok(())
        }
        Some(("dir", _)) => {
            let dir = sigmaray_ai::providers::config_dir().join("providers");
            if g.json {
                print_json(&json!({ "path": dir }));
            } else {
                println!("{}", dir.display());
            }
            Ok(())
        }
        _ => unreachable!(),
    }
}
