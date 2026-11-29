//! #263: lokale Einstellungen dieses Rechners, nicht synchronisiert (`~/.config/tippkraft/einstellungen.json`).

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Einstellungen {
    /// Abfragen im Popup mit den zuletzt eingegebenen Werten vorbelegen (F42 AC-4). `{{$Variable}}` wirkt unabhängig davon.
    pub abfragen_vorbelegen: bool,
}

impl Default for Einstellungen {
    fn default() -> Self {
        Einstellungen { abfragen_vorbelegen: true }
    }
}

impl Einstellungen {
    /// Fehlt die Datei oder ist sie kaputt: Standard
    pub fn laden(pfad: &Path) -> Self {
        std::fs::read_to_string(pfad).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// Atomar (temporäre Datei + rename), Ordner 0700 wie bei zugang.json.
    /// Läuft beim Klick im Tray in der Hauptschleife, samt `sync_all`: bei einer Datei von wenigen Bytes Millisekunden.
    /// Hängt die Platte länger als 2 s, beendet der Watchdog den Dienst und gibt die Tastaturen frei.
    pub fn speichern(&self, pfad: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::sync::privat_schreiben(pfad, json.as_bytes()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_an_und_bleibt_gespeichert_263() {
        let dir = std::env::temp_dir().join(format!("tk-einstellungen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pfad = dir.join("tippkraft/einstellungen.json");
        assert!(Einstellungen::laden(&pfad).abfragen_vorbelegen, "ohne Datei an");
        Einstellungen { abfragen_vorbelegen: false }.speichern(&pfad).unwrap();
        assert!(!Einstellungen::laden(&pfad).abfragen_vorbelegen, "aus bleibt aus");
        std::fs::write(&pfad, "kaputt").unwrap();
        assert!(Einstellungen::laden(&pfad).abfragen_vorbelegen, "kaputte Datei: Standard");
        std::fs::write(&pfad, "{}").unwrap();
        assert!(Einstellungen::laden(&pfad).abfragen_vorbelegen, "fehlender Schlüssel: Standard");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ordner_0700_und_atomar_geschrieben_263() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("tk-einstellungen-rechte-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pfad = dir.join("tippkraft/einstellungen.json");
        Einstellungen { abfragen_vorbelegen: false }.speichern(&pfad).unwrap();
        assert_eq!(std::fs::metadata(dir.join("tippkraft")).unwrap().permissions().mode() & 0o777, 0o700);
        let dateien: Vec<_> = std::fs::read_dir(dir.join("tippkraft")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(dateien, ["einstellungen.json"], "keine Reste der temporären Datei");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
