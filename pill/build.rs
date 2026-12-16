use std::path::PathBuf;

#[path = "src/settings_model.rs"]
#[allow(dead_code)]
mod settings_model;

fn main() {
    embuild::espidf::sysenv::output();

    // Build time (Unix seconds), part of BUILD_ID, so PING shows which build runs.
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    println!("cargo:rustc-env=BUILD_TIME={t}");
    println!("cargo:rerun-if-changed=src");

    provision();
}

/// Reads `secrets.yml` (or the file in `JB_SECRETS`), checks it against the settings model
/// and writes its keys as JSON to `$OUT_DIR/provision.json` for `settings::provision`.
/// Without the file, `provision.json` is empty. Errors never show a value: it can be secret.
fn provision() {
    println!("cargo:rerun-if-env-changed=JB_SECRETS");
    let path = match std::env::var_os("JB_SECRETS") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("secrets.yml"),
    };
    println!("cargo:rerun-if-changed={}", path.display());
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("provision.json");

    let json = if path.exists() {
        match check(&path) {
            Ok(json) => {
                println!("cargo:warning=settings from {} are built into the image: do not share it", path.display());
                json
            }
            Err(e) => {
                eprintln!("error: {}: {e}", path.display());
                std::process::exit(1);
            }
        }
    } else {
        String::new()
    };
    // Write only on a change: a new file time makes cargo build the crate again.
    if std::fs::read_to_string(&out).ok().as_deref() != Some(json.as_str()) {
        std::fs::write(out, json).unwrap();
    }
}

fn check(path: &std::path::Path) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    // A YAML error can quote the line: show its position only.
    let yaml: serde_json::Value = serde_yaml_ng::from_str(&text).map_err(|e| match e.location() {
        Some(l) => format!("not valid YAML (line {}, column {})", l.line(), l.column()),
        None => "not valid YAML".into(),
    })?;
    let patch = match yaml {
        serde_json::Value::Null => serde_json::Map::new(), // empty file
        serde_json::Value::Object(m) => m,
        _ => return Err("must be a mapping of setting names to values".into()),
    };
    let defaults = serde_json::to_value(settings_model::Settings::default()).unwrap();
    for (k, v) in &patch {
        let Some(d) = defaults.get(k) else {
            return Err(format!("unknown setting `{k}`"));
        };
        // Check types here, so serde errors (which quote values) cannot happen. A YAML value
        // such as 12345678 or 0123 is a number, not a string: it must have quotes.
        if d.is_string() && !v.is_string() {
            return Err(format!("`{k}` must be a string: put the value in quotes"));
        }
        if d.is_u64() && !v.is_u64() {
            return Err(format!("`{k}` must be a whole number"));
        }
        if settings_model::SECRET_FIELDS.contains(&k.as_str()) && v.as_str() == Some(settings_model::PASSWORD_MASK) {
            return Err(format!("`{k}` is the masked value from a settings read, not the password"));
        }
    }
    let patch = serde_json::Value::Object(patch);
    let merged = settings_model::Settings::default().merged(&patch)?;
    merged.validate()?;
    Ok(patch.to_string())
}
