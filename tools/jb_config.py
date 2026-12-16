"""Settings files for jb_ble.py and serial_ota.py: config.yml (YAML, needs PyYAML) or JSON.

The file holds the Wi-Fi password. Do not publish it: git ignores config.yml.
Errors name the key, never the value.
"""
import json

# Settings that are text. YAML reads 12345678 or 0123 as a number: such a value must have
# quotes, or the Pill gets a changed value (0123 becomes 123).
TEXT_KEYS = {"name", "wifi_ssid", "wifi_pass", "push_url"}


def load(path):
    with open(path, encoding="utf-8") as f:
        text = f.read()
    if path.endswith(".json"):
        data = json.loads(text)
    else:
        try:
            import yaml
        except ImportError:
            raise SystemExit("PyYAML is needed for YAML files (nix-shell -p python3Packages.pyyaml), or use JSON")
        try:
            data = yaml.safe_load(text)
        except yaml.YAMLError as e:
            mark = getattr(e, "problem_mark", None)
            where = f" (line {mark.line + 1})" if mark else ""
            raise SystemExit(f"{path}: not valid YAML{where}")
    if data is None:
        return {}
    if not isinstance(data, dict):
        raise SystemExit(f"{path}: must be a mapping of setting names to values")
    for k, v in data.items():
        if k in TEXT_KEYS and not isinstance(v, str):
            raise SystemExit(f"{path}: `{k}` must be text: put the value in quotes")
    return data


def patch(file=None, values=()):
    """The settings to write: the file (if any), then `key=value` arguments over it."""
    p = load(file) if file else {}
    for kv in values:
        k, _, v = kv.partition("=")
        if k in TEXT_KEYS:
            p[k] = v
        else:
            try:
                p[k] = json.loads(v)
            except json.JSONDecodeError:
                p[k] = v
    if not p:
        raise SystemExit("nothing to set: give key=value arguments or --file")
    return p
