//! Abstimmung mit der tippkraft-Browser-Erweiterung: Ist sie in einem Browser auf diesem Rechner installiert,
//! ersetzt in dessen Fenstern nur die Erweiterung, die Desktop-App hält sich dort heraus (sonst doppelter Text).
//! Erkannt wird an den Profilordnern. Meldet sich die Erweiterung über Native Messaging, gilt Desktop-Vorrang:
//! Dann ersetzt in dieser Browserfamilie nur die Desktop-App, auch in Adresszeile und Browserseiten.
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// ID der Firefox-Erweiterung (browser/manifest.json, browser_specific_settings.gecko.id)
const FIREFOX_ID: &str = "browser@tippkraft.com";

/// Firefox-Profilwurzeln: klassisch, XDG (ab Firefox 147), Snap, Flatpak
const FIREFOX_WURZELN: &[&str] = &[".mozilla/firefox", ".config/mozilla/firefox", "snap/firefox/common/.mozilla/firefox", ".var/app/org.mozilla.firefox/.mozilla/firefox", ".var/app/org.mozilla.firefox/config/mozilla/firefox"];
const FIREFOX_APPS: &[&str] = &["firefox", "org.mozilla.firefox", "firefox-esr", "firefox-developer-edition", "firefox-nightly", "navigator"];

/// Chromium-Familie: Familie laut Erweiterung, Konfigurationsordner (normal und Flatpak) und App-IDs der Fenster.
/// Chrome und Chromium melden sich gleich (gleicher User-Agent), deshalb teilen sie die Familie `chrome`.
const CHROMIUM: &[(&str, &[&str], &[&str])] = &[
    ("chrome", &[".config/google-chrome", ".config/google-chrome-beta", ".var/app/com.google.Chrome/config/google-chrome"], &["google-chrome", "google-chrome-beta", "com.google.chrome"]),
    ("chrome", &[".config/chromium", "snap/chromium/common/chromium", ".var/app/org.chromium.Chromium/config/chromium"], &["chromium", "chromium-browser", "org.chromium.chromium"]),
    ("brave", &[".config/BraveSoftware/Brave-Browser", ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser"], &["brave-browser", "com.brave.browser"]),
    ("edge", &[".config/microsoft-edge", ".var/app/com.microsoft.Edge/config/microsoft-edge"], &["microsoft-edge", "com.microsoft.edge"]),
    ("vivaldi", &[".config/vivaldi", ".var/app/com.vivaldi.Vivaldi/config/vivaldi"], &["vivaldi", "vivaldi-stable", "com.vivaldi.vivaldi"]),
];

/// Browserfamilien, die die Erweiterung melden darf
pub const FAMILIEN: &[&str] = &["firefox", "chrome", "brave", "vivaldi", "edge"];
/// Name des Native-Messaging-Hosts, unter dem die Erweiterung die Desktop-App erreicht
pub const HOST: &str = "com.tippkraft.desktop";
/// Store-ID der Erweiterung im Chrome Web Store (auch Edge, Brave, Vivaldi installieren sie von dort)
pub const CHROME_ID: &str = "jflffkpfmdgdjigachlmcjbmegopbpje";
/// Ab dieser Meldungsdauer ersetzt der Desktop: Die Erweiterung hält sich ab der Zusage heraus, eine Lücke ist besser als doppelter Text.
pub const VERZUG: Duration = Duration::from_secs(2);
/// So lange gilt eine Meldung; die Erweiterung übernimmt nach Fehlern erst 5 s später wieder.
pub const GUELTIG: Duration = Duration::from_secs(150);
const MAX_NACHRICHT: usize = 256;

/// Zeit seit dem Start des Rechners inklusive Ruhezustand (CLOCK_BOOTTIME), wie `Date.now()` der Erweiterung;
/// `Instant` stünde im Ruhezustand still, dann gäbe es nach dem Aufwachen doppelten Text.
pub type Zeit = Duration;

pub fn jetzt() -> Zeit {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

fn unterordner(p: &Path) -> Vec<PathBuf> {
    fs::read_dir(p).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
}

fn json(p: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string(p).ok()?).ok()
}

/// Nur eine aktive Erweiterung zählt; ist sie bloß installiert und abgeschaltet, ersetzt sonst niemand.
/// Unlesbare Angaben zählen als nicht vorhanden: lieber doppelt ersetzt als gar nicht.
fn firefox_hat(home: &Path) -> bool {
    FIREFOX_WURZELN.iter().flat_map(|w| unterordner(&home.join(w))).any(|profil| {
        json(&profil.join("extensions.json")).is_some_and(|d| {
            d["addons"].as_array().is_some_and(|a| a.iter().any(|x| x["id"] == FIREFOX_ID && x["active"] == true))
        })
    })
}

/// Chromium führt den Zustand unter extensions.settings.<id>, maßgeblich in Secure Preferences, sonst in Preferences.
fn chromium_aktiv(profil: &Path, id: &str) -> bool {
    let eintrag = ["Secure Preferences", "Preferences"].iter().filter_map(|f| json(&profil.join(f))).find_map(|d| {
        let e = d["extensions"]["settings"][id].clone();
        e.is_object().then_some(e)
    });
    eintrag.is_some_and(|e| {
        !(e["state"] == 0
            || e["disable_reasons"].as_u64().is_some_and(|n| n != 0)
            || e["disable_reasons"].as_array().is_some_and(|a| !a.is_empty()))
    })
}

/// Chromium speichert Erweiterungen unter <Profil>/Extensions/<id>/<version>/manifest.json.
/// Die Store-ID kennen wir vorab nicht, deshalb erkennen wir tippkraft an der Adresse im Manifest.
fn chromium_hat(home: &Path, wurzeln: &[&str]) -> bool {
    wurzeln.iter().flat_map(|w| unterordner(&home.join(w))).any(|profil| {
        unterordner(&profil.join("Extensions")).iter().any(|id| {
            let tippkraft = unterordner(id).iter().any(|v| fs::read_to_string(v.join("manifest.json")).is_ok_and(|m| m.contains("https://tippkraft.com")));
            tippkraft && id.file_name().and_then(|n| n.to_str()).is_some_and(|n| chromium_aktiv(&profil, n))
        })
    })
}

/// App-IDs (klein geschrieben) der Browser, in denen die Erweiterung installiert ist
pub fn mit_erweiterung(home: &Path) -> Vec<String> {
    let mut apps: Vec<&str> = vec![];
    if firefox_hat(home) {
        apps.extend(FIREFOX_APPS);
    }
    for (_, wurzeln, ids) in CHROMIUM {
        if chromium_hat(home, wurzeln) {
            apps.extend(*ids);
        }
    }
    apps.into_iter().map(String::from).collect()
}

/// Browserfamilie einer App-ID, `None` für Fenster, die keine bekannten Browser sind
pub fn familie(app: &str) -> Option<&'static str> {
    if FIREFOX_APPS.contains(&app) {
        return Some("firefox");
    }
    CHROMIUM.iter().find(|(_, _, ids)| ids.contains(&app)).map(|(f, _, _)| *f)
}

/// Gültiger Familienname als feste Zeichenkette (für Protokoll und Meldungstabelle)
pub fn familie_name(name: &str) -> Option<&'static str> {
    FAMILIEN.iter().find(|f| **f == name).copied()
}

/// App-IDs, in denen der Desktop sich heraushält: alle Browser mit aktiver Erweiterung,
/// außer Familien, deren letzte Meldung mindestens `VERZUG` und weniger als `GUELTIG` alt ist.
/// Genau bei `GUELTIG` übernimmt eine Erweiterung, die seit ihrer Zusage nichts mehr gehört hat, schon wieder.
pub fn nachgeben(aktiv: &[String], meldungen: &HashMap<&'static str, Zeit>, jetzt: Zeit) -> Vec<String> {
    let vorrang = |app: &str| {
        familie(app).and_then(|f| meldungen.get(f)).is_some_and(|m| {
            let alter = jetzt.saturating_sub(*m);
            (VERZUG..GUELTIG).contains(&alter)
        })
    };
    aktiv.iter().filter(|a| !vorrang(a)).cloned().collect()
}

/// Meldung eintragen. Eine laufende Übernahme bleibt bestehen und gilt ab jetzt weitere `GUELTIG - VERZUG`;
/// sonst beginnt der Verzug, und ein Auffrischen während des Verzugs verschiebt ihn nicht.
pub fn melden(meldungen: &mut HashMap<&'static str, Zeit>, familie: &'static str, jetzt: Zeit) {
    let neu = match meldungen.get(familie) {
        Some(m) if jetzt.saturating_sub(*m) < GUELTIG => (*m).max(jetzt.saturating_sub(VERZUG)),
        _ => jetzt,
    };
    meldungen.insert(familie, neu);
}

/// Familie aus einer Anfrage der Erweiterung; nur genau `{"v":1,"browser":"<familie>"}` bis 256 Byte gilt.
pub fn anfrage(nachricht: &[u8]) -> Option<&'static str> {
    if nachricht.len() > MAX_NACHRICHT {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(nachricht).ok()?;
    let o = v.as_object()?;
    if o.len() != 2 || o.get("v")?.as_u64() != Some(1) {
        return None;
    }
    familie_name(o.get("browser")?.as_str()?)
}

/// Antwort des Hosts. `dienst` fragt den laufenden Dienst (`browser-da <familie>`); nur `ja` ist eine Zusage.
/// Ungültige Anfragen erreichen den Dienst nie, damit sie keine Meldung auslösen.
pub fn host_antwort(nachricht: &[u8], dienst: impl FnOnce(&str) -> Option<String>) -> Vec<u8> {
    let da = anfrage(nachricht).is_some_and(|f| dienst(&format!("browser-da {f}")).as_deref() == Some("ja"));
    format!(r#"{{"v":1,"desktop":{da}}}"#).into_bytes()
}

/// Eine Native-Messaging-Runde: Länge (4 Byte, native Reihenfolge) und JSON lesen, Antwort im selben Format schreiben.
pub fn host(ein: &mut impl Read, aus: &mut impl Write, dienst: impl FnOnce(&str) -> Option<String>) -> std::io::Result<()> {
    let mut laenge = [0u8; 4];
    ein.read_exact(&mut laenge)?;
    let laenge = u32::from_ne_bytes(laenge) as usize;
    let mut nachricht = vec![];
    // zu lange Nachrichten nicht lesen, sondern mit einer Absage beantworten
    if laenge <= MAX_NACHRICHT {
        nachricht.resize(laenge, 0);
        ein.read_exact(&mut nachricht)?;
    } else {
        nachricht.resize(MAX_NACHRICHT + 1, 0);
    }
    let antwort = host_antwort(&nachricht, dienst);
    aus.write_all(&(antwort.len() as u32).to_ne_bytes())?;
    aus.write_all(&antwort)?;
    aus.flush()
}

/// Host-Manifeste (Ziel, Inhalt) für jeden vorhandenen Browser-Ordner; keine System- und keine Sandbox-Ordner,
/// weil der Dienst als Nutzer schreibt und der Host aus Flatpak und Snap heraus nicht startbar wäre.
pub fn manifeste(home: &Path, config: &Path, exe: &Path) -> Vec<(&'static str, PathBuf, String)> {
    // serde_json würde bei einem Pfad ohne UTF-8 abstürzen; ohne Pfad gibt es kein brauchbares Manifest
    let Some(exe) = exe.to_str() else {
        crate::protokoll!(Warnung, "nm_manifest_failed", browser = "all");
        return vec![];
    };
    let inhalt = |schluessel: &str, wert: String| {
        let mut m = serde_json::json!({"name": HOST, "description": "tippkraft desktop app", "path": exe, "type": "stdio"});
        m[schluessel] = serde_json::json!([wert]);
        serde_json::to_string_pretty(&m).unwrap_or_default() + "\n"
    };
    let firefox = inhalt("allowed_extensions", FIREFOX_ID.into());
    let chrome = inhalt("allowed_origins", format!("chrome-extension://{CHROME_ID}/"));
    let ziele = [
        ("firefox", home.join(".mozilla"), "native-messaging-hosts", &firefox),
        ("firefox", config.join("mozilla"), "native-messaging-hosts", &firefox),
        ("chrome", config.join("google-chrome"), "NativeMessagingHosts", &chrome),
        ("chromium", config.join("chromium"), "NativeMessagingHosts", &chrome),
        ("brave", config.join("BraveSoftware/Brave-Browser"), "NativeMessagingHosts", &chrome),
        ("vivaldi", config.join("vivaldi"), "NativeMessagingHosts", &chrome),
        ("edge", config.join("microsoft-edge"), "NativeMessagingHosts", &chrome),
    ];
    ziele.into_iter().filter(|(_, ordner, _, _)| ordner.is_dir()).map(|(b, ordner, unter, i)| (b, ordner.join(unter).join(format!("{HOST}.json")), i.clone())).collect()
}

/// Manifeste schreiben, nur bei geändertem Inhalt; ein Fehler betrifft nur diesen Browser.
pub fn manifeste_schreiben(home: &Path, config: &Path, exe: &Path) {
    for (browser, ziel, inhalt) in manifeste(home, config, exe) {
        if fs::read_to_string(&ziel).is_ok_and(|alt| alt == inhalt) {
            continue;
        }
        let ok = ziel.parent().is_some_and(|o| fs::create_dir_all(o).is_ok()) && fs::write(&ziel, &inhalt).is_ok();
        if !ok {
            crate::protokoll!(Warnung, "nm_manifest_failed", browser = browser);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heim(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("tippkraft-browser-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn ohne_erweiterung_leer() {
        let h = heim("leer");
        fs::create_dir_all(h.join(".mozilla/firefox/abc.default/extensions")).unwrap();
        fs::create_dir_all(h.join(".config/google-chrome/Default/Extensions/xyz/1.0")).unwrap();
        fs::write(h.join(".config/google-chrome/Default/Extensions/xyz/1.0/manifest.json"), r#"{"homepage_url":"https://example.com"}"#).unwrap();
        assert!(mit_erweiterung(&h).is_empty());
    }

    #[test]
    fn firefox_auch_als_snap() {
        let h = heim("snap");
        let ext = h.join("snap/firefox/common/.mozilla/firefox/q1.default-release/extensions");
        fs::create_dir_all(&ext).unwrap();
        fs::write(ext.join("browser@tippkraft.com.xpi"), b"").unwrap();
        fs::write(ext.join("../extensions.json"), r#"{"addons":[{"id":"browser@tippkraft.com","active":true}]}"#).unwrap();
        let a = mit_erweiterung(&h);
        assert!(a.contains(&"firefox".to_string()) && a.contains(&"org.mozilla.firefox".to_string()));
        assert!(!a.contains(&"google-chrome".to_string()));
    }

    #[test]
    fn chrome_an_der_adresse_im_manifest() {
        let h = heim("chrome");
        let v = h.join(".config/google-chrome/Profile 1/Extensions/abcdefghijklmnopabcdefghijklmnop/0.1.1_0");
        fs::create_dir_all(&v).unwrap();
        fs::write(v.join("manifest.json"), r#"{"homepage_url":"https://tippkraft.com/help/browser-extension.html"}"#).unwrap();
        fs::write(h.join(".config/google-chrome/Profile 1/Secure Preferences"), r#"{"extensions":{"settings":{"abcdefghijklmnopabcdefghijklmnop":{"state":1}}}}"#).unwrap();
        let a = mit_erweiterung(&h);
        assert!(a.contains(&"google-chrome".to_string()));
        assert!(!a.contains(&"firefox".to_string()) && !a.contains(&"chromium".to_string()));
    }

    #[test]
    fn abgeschaltete_erweiterung_zaehlt_nicht() {
        let h = heim("aus");
        let ext = h.join(".config/mozilla/firefox/p.default-release/extensions");
        fs::create_dir_all(&ext).unwrap();
        fs::write(ext.join("browser@tippkraft.com.xpi"), b"").unwrap();
        fs::write(ext.join("../extensions.json"), r#"{"addons":[{"id":"browser@tippkraft.com","active":false,"userDisabled":true}]}"#).unwrap();
        let v = h.join(".config/chromium/Default/Extensions/abcdefghijklmnopabcdefghijklmnop/0.1.3_0");
        fs::create_dir_all(&v).unwrap();
        fs::write(v.join("manifest.json"), r#"{"homepage_url":"https://tippkraft.com/"}"#).unwrap();
        let prefs = h.join(".config/chromium/Default/Preferences");
        fs::write(&prefs, r#"{"extensions":{"settings":{"abcdefghijklmnopabcdefghijklmnop":{"disable_reasons":[1]}}}}"#).unwrap();
        assert!(mit_erweiterung(&h).is_empty());
        // Secure Preferences geht vor: dort aus, in Preferences veraltet an
        let sicher = h.join(".config/chromium/Default/Secure Preferences");
        fs::write(&sicher, r#"{"extensions":{"settings":{"abcdefghijklmnopabcdefghijklmnop":{"disable_reasons":1}}}}"#).unwrap();
        fs::write(&prefs, r#"{"extensions":{"settings":{"abcdefghijklmnopabcdefghijklmnop":{"state":1}}}}"#).unwrap();
        assert!(mit_erweiterung(&h).is_empty());
        fs::remove_file(&sicher).unwrap();
        // ohne lesbaren Zustand: ebenfalls nicht vorhanden
        fs::write(&prefs, "kaputt").unwrap();
        fs::remove_file(ext.join("../extensions.json")).unwrap();
        assert!(mit_erweiterung(&h).is_empty());
    }

    fn firefox() -> Vec<String> {
        FIREFOX_APPS.iter().map(|a| a.to_string()).collect()
    }

    fn sek(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    #[test]
    fn uhr_zaehlt_wie_der_ruhezustand() {
        let uptime: f64 = fs::read_to_string("/proc/uptime").unwrap().split_whitespace().next().unwrap().parse().unwrap();
        assert!((jetzt().as_secs_f64() - uptime).abs() < 2.0, "CLOCK_BOOTTIME wie /proc/uptime");
    }

    #[test]
    fn uhrensprung_im_ruhezustand_beendet_die_meldung() {
        let t0 = jetzt();
        let m = HashMap::from([("firefox", t0)]);
        assert!(nachgeben(&firefox(), &m, t0 + sek(30.0)).is_empty());
        assert!(!nachgeben(&firefox(), &m, t0 + sek(30.0) + sek(600.0)).is_empty(), "nach 10 min Ruhezustand ersetzt der Desktop");
    }

    #[test]
    fn programmpfad_ohne_utf8_ueberspringt_die_manifeste() {
        use std::os::unix::ffi::OsStrExt;
        let h = heim("utf8");
        fs::create_dir_all(h.join(".mozilla")).unwrap();
        let exe = Path::new(std::ffi::OsStr::from_bytes(b"/opt/t\xff/tippkraft"));
        assert!(manifeste(&h, &h.join(".config"), exe).is_empty());
        assert!(!manifeste(&h, &h.join(".config"), Path::new("/opt/tippkraft")).is_empty());
    }

    #[test]
    fn werte_wie_in_der_spec() {
        assert_eq!((VERZUG, GUELTIG), (sek(2.0), sek(150.0)));
    }

    #[test]
    fn nachgeben_an_den_grenzen() {
        let t0 = Duration::ZERO;
        let m = HashMap::from([("firefox", t0)]);
        let ersetzt = |alter: f64| nachgeben(&firefox(), &m, t0 + sek(alter)).is_empty();
        assert!(!ersetzt(0.0) && !ersetzt(1.9), "erst 2 s nach der Meldung");
        assert!(ersetzt(2.0) && ersetzt(149.9));
        assert!(!ersetzt(150.0) && !ersetzt(150.1), "abgelaufene Meldung");
        assert_eq!(nachgeben(&firefox(), &HashMap::new(), t0), firefox(), "nach Neustart ohne Meldung wie bisher heraushalten");
    }

    #[test]
    fn nachgeben_pro_familie() {
        let t0 = Duration::ZERO;
        let aktiv: Vec<String> = ["firefox", "google-chrome", "chromium", "brave-browser"].map(String::from).to_vec();
        let m = HashMap::from([("chrome", t0)]);
        assert_eq!(nachgeben(&aktiv, &m, t0 + sek(10.0)), ["firefox", "brave-browser"], "Chrome und Chromium teilen sich die Meldung");
        let m = HashMap::from([("chrome", t0), ("firefox", t0 + sek(5.0))]);
        assert_eq!(nachgeben(&aktiv, &m, t0 + sek(6.0)), ["firefox", "brave-browser"]);
        assert_eq!(nachgeben(&aktiv, &m, t0 + sek(7.0)), ["brave-browser"]);
        assert_eq!(nachgeben(&aktiv, &m, t0 + sek(151.0)), ["google-chrome", "chromium", "brave-browser"]);
    }

    #[test]
    fn anfrage_nur_in_fester_form() {
        assert_eq!(anfrage(br#"{"v":1,"browser":"firefox"}"#), Some("firefox"));
        assert_eq!(anfrage(br#"{"browser":"edge","v":1}"#), Some("edge"));
        for falsch in [
            &br#"{"v":2,"browser":"firefox"}"#[..],
            br#"{"v":"1","browser":"firefox"}"#,
            br#"{"v":1,"browser":"opera"}"#,
            br#"{"v":1}"#,
            br#"{"v":1,"browser":"firefox","x":1}"#,
            br#"[1]"#,
            b"kein json",
            b"",
        ] {
            assert_eq!(anfrage(falsch), None, "{}", String::from_utf8_lossy(falsch));
        }
        let lang = format!(r#"{{"v":1,"browser":"firefox","x":"{}"}}"#, "a".repeat(300));
        assert_eq!(anfrage(lang.as_bytes()), None);
    }

    #[test]
    fn antwort_enthaelt_nur_v_und_desktop() {
        let anfrage = br#"{"v":1,"browser":"chrome"}"#;
        for (dienst, erwartet) in [(Some("ja"), true), (Some("nein"), false), (None, false), (Some("unbekannter Befehl"), false), (Some(""), false)] {
            let mut gefragt = None;
            let a = host_antwort(anfrage, |b| {
                gefragt = Some(b.to_string());
                dienst.map(String::from)
            });
            assert_eq!(String::from_utf8(a).unwrap(), format!(r#"{{"v":1,"desktop":{erwartet}}}"#));
            assert_eq!(gefragt.as_deref(), Some("browser-da chrome"));
        }
        let a = host_antwort(br#"{"v":1,"browser":"opera"}"#, |_| panic!("ungültige Anfrage darf den Dienst nicht erreichen"));
        assert_eq!(a, br#"{"v":1,"desktop":false}"#);
    }

    fn gerahmt(n: &[u8]) -> Vec<u8> {
        [&(n.len() as u32).to_ne_bytes()[..], n].concat()
    }

    #[test]
    fn host_liest_und_schreibt_gerahmt() {
        let mut aus = vec![];
        host(&mut &gerahmt(br#"{"v":1,"browser":"firefox"}"#)[..], &mut aus, |_| Some("ja".into())).unwrap();
        assert_eq!(aus, gerahmt(br#"{"v":1,"desktop":true}"#));
        // angekündigte Länge über 256 Byte: Absage, ohne den Rest zu lesen und ohne den Dienst zu fragen
        let mut aus = vec![];
        host(&mut &(1000u32.to_ne_bytes())[..], &mut aus, |_| panic!("zu lang")).unwrap();
        assert_eq!(aus, gerahmt(br#"{"v":1,"desktop":false}"#));
        assert!(host(&mut &[1u8, 0][..], &mut vec![], |_| None).is_err(), "abgeschnittene Länge");
    }

    #[test]
    fn manifeste_nur_fuer_vorhandene_browser() {
        let h = heim("manifeste");
        let config = h.join(".config");
        fs::create_dir_all(h.join(".mozilla")).unwrap();
        fs::create_dir_all(config.join("google-chrome")).unwrap();
        let exe = Path::new("/usr/bin/tippkraft");
        let m = manifeste(&h, &config, exe);
        let ziele: Vec<_> = m.iter().map(|(b, p, _)| (*b, p.strip_prefix(&h).unwrap().to_path_buf())).collect();
        assert_eq!(ziele, [("firefox", PathBuf::from(".mozilla/native-messaging-hosts/com.tippkraft.desktop.json")), ("chrome", PathBuf::from(".config/google-chrome/NativeMessagingHosts/com.tippkraft.desktop.json"))]);
        assert_eq!(m[0].2, "{\n  \"allowed_extensions\": [\n    \"browser@tippkraft.com\"\n  ],\n  \"description\": \"tippkraft desktop app\",\n  \"name\": \"com.tippkraft.desktop\",\n  \"path\": \"/usr/bin/tippkraft\",\n  \"type\": \"stdio\"\n}\n");
        assert_eq!(m[1].2, "{\n  \"allowed_origins\": [\n    \"chrome-extension://jflffkpfmdgdjigachlmcjbmegopbpje/\"\n  ],\n  \"description\": \"tippkraft desktop app\",\n  \"name\": \"com.tippkraft.desktop\",\n  \"path\": \"/usr/bin/tippkraft\",\n  \"type\": \"stdio\"\n}\n");
        manifeste_schreiben(&h, &config, exe);
        assert_eq!(fs::read_to_string(&m[1].1).unwrap(), m[1].2);
        // nicht beschreibbarer Ordner: die anderen Browser bekommen ihr Manifest trotzdem
        fs::remove_dir_all(config.join("google-chrome")).unwrap();
        fs::write(config.join("google-chrome"), b"").unwrap();
        fs::create_dir_all(config.join("vivaldi/NativeMessagingHosts")).unwrap();
        manifeste_schreiben(&h, &config, exe);
        assert!(config.join("vivaldi/NativeMessagingHosts/com.tippkraft.desktop.json").exists());
    }

    #[test]
    fn auffrischen_ohne_luecke() {
        let t0 = Duration::ZERO;
        let mut m = HashMap::new();
        melden(&mut m, "firefox", t0);
        melden(&mut m, "firefox", t0 + sek(1.0));
        assert!(!nachgeben(&firefox(), &m, t0 + sek(1.9)).is_empty(), "Auffrischen im Verzug verlängert den Verzug nicht, verkürzt ihn aber auch nicht");
        assert!(nachgeben(&firefox(), &m, t0 + sek(2.0)).is_empty());
        melden(&mut m, "firefox", t0 + sek(61.0));
        assert!(nachgeben(&firefox(), &m, t0 + sek(61.5)).is_empty(), "eine laufende Übernahme bleibt beim Auffrischen bestehen");
        assert!(nachgeben(&firefox(), &m, t0 + sek(61.0 + 147.9)).is_empty());
        assert!(!nachgeben(&firefox(), &m, t0 + sek(61.0 + 148.0)).is_empty(), "gültig bis 150 s nach der eingetragenen Zeit");
        melden(&mut m, "firefox", t0 + sek(400.0));
        assert!(!nachgeben(&firefox(), &m, t0 + sek(401.0)).is_empty(), "nach Ablauf gilt der Verzug wieder");
    }

    /// Modell der Erweiterung (Regel aus der Spec): heraushalten bis 150 s nach der Zusage, nach Fehlern bis 155 s.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    enum Antwort {
        Keine,
        Zusage,
        Absage,
        Fehler,
    }

    fn erweiterung_ersetzt(letzte: Antwort, zusage: Option<Zeit>, jetzt: Zeit) -> bool {
        let alter = zusage.and_then(|z| jetzt.checked_sub(z));
        let raus = match letzte {
            Antwort::Zusage => alter.is_some_and(|a| a < sek(150.0)),
            Antwort::Fehler => alter.is_some_and(|a| a < sek(155.0)),
            _ => false,
        };
        !raus
    }

    #[derive(Clone, Copy, Debug)]
    enum Ereignis {
        Zusage,
        Absage,
        Fehler,
        Zeitsprung,
        Neustart,
    }

    #[derive(Clone)]
    struct Zustand {
        jetzt: Zeit,
        meldungen: HashMap<&'static str, Zeit>,
        letzte: Antwort,
        zusage: Option<Zeit>,
    }

    const SPRUNG: Duration = Duration::from_secs(61);

    /// Prüft zwischen zwei Ereignissen an jedem Zeitpunkt, an dem sich etwas ändern kann.
    fn keine_doppelung(z: &Zustand, folge: &[Ereignis]) {
        let bis = z.jetzt + SPRUNG;
        let mut punkte = vec![z.jetzt, bis];
        for basis in z.meldungen.values().copied().chain(z.zusage) {
            for grenze in [VERZUG, GUELTIG, sek(155.0)] {
                let g = basis + grenze;
                for p in [g - sek(0.001), g, g + sek(0.001)] {
                    if p >= z.jetzt && p <= bis {
                        punkte.push(p);
                    }
                }
            }
        }
        let aktiv = ["firefox".to_string()];
        for p in punkte {
            let desktop = nachgeben(&aktiv, &z.meldungen, p).is_empty();
            assert!(!(desktop && erweiterung_ersetzt(z.letzte, z.zusage, p)), "doppelt bei +{:?} nach {folge:?}", p - z.jetzt);
        }
    }

    /// Folgen, die in denselben relativen Zustand führen, verhalten sich danach gleich; Zeiten über 300 s spielen keine Rolle mehr.
    type Schluessel = (Option<u128>, Option<u128>, Antwort, usize);

    fn alle_folgen(z: Zustand, folge: &mut Vec<Ereignis>, tiefe: usize, gesehen: &mut std::collections::HashSet<Schluessel>) {
        let rel = |t: Option<&Zeit>| t.map(|t| (z.jetzt - *t).as_millis().min(300_000));
        if folge.len() == tiefe || !gesehen.insert((rel(z.meldungen.get("firefox")), rel(z.zusage.as_ref()), z.letzte, tiefe - folge.len())) {
            return;
        }
        for e in [Ereignis::Zusage, Ereignis::Absage, Ereignis::Fehler, Ereignis::Zeitsprung, Ereignis::Neustart] {
            let mut n = z.clone();
            match e {
                // der Dienst trägt die Meldung ein, bevor die Antwort die Erweiterung erreicht
                Ereignis::Zusage => {
                    melden(&mut n.meldungen, "firefox", n.jetzt);
                    (n.letzte, n.zusage) = (Antwort::Zusage, Some(n.jetzt));
                }
                Ereignis::Absage => {
                    n.meldungen.remove("firefox");
                    n.letzte = Antwort::Absage;
                }
                Ereignis::Fehler => n.letzte = Antwort::Fehler,
                Ereignis::Zeitsprung => n.jetzt += SPRUNG,
                Ereignis::Neustart => n.meldungen.clear(),
            }
            folge.push(e);
            keine_doppelung(&n, folge);
            alle_folgen(n, folge, tiefe, gesehen);
            folge.pop();
        }
    }

    #[test]
    fn nie_doppelt_ueber_alle_folgen_aus_zehn_schritten() {
        let start = Zustand { jetzt: sek(1000.0), meldungen: HashMap::new(), letzte: Antwort::Keine, zusage: None };
        alle_folgen(start, &mut vec![], 10, &mut Default::default());
    }
}
