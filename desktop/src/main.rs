//! tippkraft: Textexpander für Wayland.
//! `run` übernimmt die Tastaturen exklusiv, reicht jede Taste über eine uinput-Tastatur weiter
//! und hält nur die Auslösetaste eines passenden Kürzels zurück.

use std::collections::HashSet;
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, Device, EventType, InputEvent, KeyCode};
use tippkraft::engine::{Eingabe, Engine, Entscheidung, nach_popup};
use tippkraft::format::Aktion;
use tippkraft::format::{self, Stand};
use tippkraft::sync::{self, Pfade, Verbindung, Zugang};
use tippkraft::i18n::{self, Sprache, T, tr};
use tippkraft::protokoll::Wert;
use tippkraft::{protokoll, steuerung, wayland};
use xkbcommon::xkb;

// Unter hoher Systemlast (parallele Builds) blieb die Hauptschleife über 2 s ohne Herzschlag, ohne zu hängen
// Länger nicht: Bei einem echten Hänger hilft der Notausschalter nicht, die Tastatur ist so lange tot
const WATCHDOG: Duration = Duration::from_secs(5);
/// Hängt die Hauptschleife, wenn ihr Herzschlag so alt ist?
fn haengt(alter_ms: u64) -> bool {
    alter_ms > WATCHDOG.as_millis() as u64
}
const WEITERGABE_NAME: &str = "tippkraft-weitergabe";

enum Ereignis {
    Taste { key: KeyCode, wert: i32 },
    Klick,
    Fokus(Option<String>),
    Sync(sync::Meldung),
    Steuerung(String, Sender<String>),
    /// Popup geschlossen: Werte oder `None` bei Abbruch (F8)
    Tray(tippkraft::tray::TrayAktion),
    /// Meldung der Browser-Erweiterung über den Host, mit Eingangszeit am Steuer-Socket
    BrowserDa(String, Instant, Sender<String>),
    PopupFertig { werte: Option<std::collections::HashMap<String, String>>, loeschen: usize, inhalt: String, html: Option<String>, gross: bool, abbruch: Vec<Aktion>, auto: tippkraft::format::Automatisch },
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pfade = Pfade::aus_umgebung();
    if als_host(&args) {
        native_host(&pfade.socket);
        return;
    }
    // Sprache aus dem gespeicherten Stand (Account), sonst Systemsprache (F15)
    i18n::setzen(Sprache::fuer(stand_laden(&pfade.stand).sprache.as_deref()));
    let ergebnis = match args.first().map(String::as_str) {
        Some("run") => run(&args[1..], pfade),
        Some("verbinden" | "connect") => verbinden(&pfade, &args[1..]),
        Some("account" | "konto") => konto(&pfade, &args[1..]),
        Some("login") => Err(format!("{}\n\n{}", tr(T::LoginWeg), tr(T::Hilfe))),
        Some("status") => status(&pfade),
        Some("pause") => pause(&pfade),
        Some("logs") => logs(&pfade, &args[1..]),
        Some("einrichten" | "setup") => einrichten(&args[1..]),
        Some("popup") => popup(),
        // F22: zeigt jeden erkannten Fensterwechsel (Fehlersuche, Container-Tests)
        Some("focus" | "fokus") => {
            tippkraft::fokus::dauerhaft(|app| {
                use std::io::Write;
                println!("focus: {}", app.as_deref().unwrap_or("-"));
                let _ = std::io::stdout().flush();
            });
            Ok(())
        }
        // F11: setzt die Zwischenablage über ext-data-control und stellt sie nach 3 s wieder her (Container-Test)
        Some("ablage-test") => (|| {
            use tippkraft::uinput::Zwischenablage;
            let mut a = tippkraft::ablage::KdeAblage::starten()?;
            a.setzen(args.get(1).map(String::as_str).unwrap_or("tippkraft"), &|| {})?;
            println!("gesetzt");
            std::thread::sleep(Duration::from_secs(3));
            a.zuruecksetzen(&|| {});
            println!("zurück");
            std::thread::sleep(Duration::from_secs(3));
            Ok(())
        })(),
        Some("uebersicht" | "overview") => {
            let stand = std::fs::read_to_string(&pfade.stand).ok().and_then(|j| format::parse(&j).ok()).unwrap_or_default();
            tippkraft::uebersicht::zeigen(stand, &pfade.socket.with_file_name("tippkraft-uebersicht.lock"))
        }
        _ => {
            println!("{}", tr(T::Hilfe));
            return;
        }
    };
    if let Err(e) = ergebnis {
        eprintln!("tippkraft: {e}");
        protokoll!(Info, "exit", error = Wert::fehler(&e)); // nur im Daemon, dort ins Protokoll
        protokoll::leeren();
        std::process::exit(1);
    }
}

/// `tippkraft popup`: vom Daemon gestartet, Anfrage auf stdin, Werte auf stdout, Exit 1 bei Abbruch
fn popup() -> Result<(), String> {
    let anfrage: tippkraft::popup::Anfrage = serde_json::from_reader(std::io::stdin()).map_err(|e| format!("Popup-Anfrage: {e}"))?;
    match tippkraft::popup::zeigen(anfrage)? {
        Some(werte) => {
            println!("{}", serde_json::to_string(&tippkraft::popup::Antwort { werte }).unwrap());
            Ok(())
        }
        None => std::process::exit(1),
    }
}

/// Startet das Popup als eigenen Prozess, damit die Hauptschleife (Tastenweitergabe, Watchdog) weiterläuft
#[allow(clippy::too_many_arguments)]
fn popup_starten(tx: Sender<Ereignis>, titel: String, loeschen: usize, inhalt: String, html: Option<String>, gross: bool, abbruch: Vec<Aktion>, auto: tippkraft::format::Automatisch, vorbelegen: bool) {
    std::thread::spawn(move || {
        let programm = std::env::var_os("TIPPKRAFT_POPUP").map(PathBuf::from).or_else(|| std::env::current_exe().ok()).unwrap_or_else(|| "tippkraft".into());
        let anfrage = serde_json::to_string(&tippkraft::popup::Anfrage { titel, inhalt: inhalt.clone(), auto: auto.clone(), vorbelegen }).unwrap();
        let werte = (|| {
            let mut kind = std::process::Command::new(&programm).arg("popup").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().ok()?;
            std::io::Write::write_all(&mut kind.stdin.take()?, anfrage.as_bytes()).ok()?;
            let out = kind.wait_with_output().ok()?;
            if !out.status.success() {
                return None;
            }
            serde_json::from_slice::<tippkraft::popup::Antwort>(&out.stdout).ok().map(|a| a.werte)
        })();
        let _ = tx.send(Ereignis::PopupFertig { werte, loeschen, inhalt, html, gross, abbruch, auto });
    });
}

fn benachrichtigen(text: &str) {
    if std::env::var_os("TIPPKRAFT_KEINE_BENACHRICHTIGUNG").is_none() {
        let _ = std::process::Command::new("notify-send").args(["-a", "tippkraft", "-t", "4000", text]).status();
    }
}

fn verbinden(pfade: &Pfade, args: &[String]) -> Result<(), String> {
    let server = match args {
        [] => None,
        [o, url] if o == "--server" => Some(url.as_str()),
        _ => return Err(tr(T::Hilfe).to_string()),
    };
    let browser = std::env::var("TIPPKRAFT_BROWSER").unwrap_or_else(|_| "xdg-open".into());
    match sync::verbinden(pfade, server, &browser) {
        Ok((server, n)) => {
            let text = i18n::f(i18n::aktuell(), T::VerbundenMit, &[&server, &n]);
            println!("{text}");
            benachrichtigen(&format!("tippkraft: {text}"));
            Ok(())
        }
        Err(e) => {
            // auch sichtbar, wenn über den App-Starter ohne Terminal gestartet
            benachrichtigen(&format!("tippkraft: {e}"));
            Err(e)
        }
    }
}

/// #196: Konten anzeigen, wechseln, entfernen
fn konto(pfade: &Pfade, args: &[String]) -> Result<(), String> {
    let konten = sync::konten_laden(pfade);
    if konten.is_empty() {
        return Err(tr(T::KontoKeine).into());
    }
    let finden = |w: &str| sync::konto_finden(&konten, w).ok_or_else(|| i18n::f(i18n::aktuell(), T::KontoUnbekannt, &[&w]));
    match args {
        [] => {
            let aktiv = sync::aktiv_index(pfade, &konten);
            for (i, k) in konten.iter().enumerate() {
                println!("{} {}  {}", if aktiv == Some(i) { "*" } else { " " }, i + 1, k.name());
            }
            println!("\n{}", tr(T::KontoHinweis));
            Ok(())
        }
        [o, w] if o == "remove" || o == "entfernen" => {
            let weg = sync::konto_entfernen(pfade, finden(w)?)?;
            println!("{}", i18n::f(i18n::aktuell(), T::KontoEntfernt, &[&weg.name()]));
            Ok(())
        }
        [w] => {
            let z = &konten[finden(w)?];
            match sync::konto_wechseln(pfade, z) {
                Ok(n) => {
                    let text = i18n::f(i18n::aktuell(), T::KontoGewechselt, &[&z.name(), &n]);
                    println!("{text}");
                    benachrichtigen(&format!("tippkraft: {text}"));
                    Ok(())
                }
                Err(e) => {
                    benachrichtigen(&format!("tippkraft: {e}"));
                    Err(e)
                }
            }
        }
        _ => Err(tr(T::Hilfe).to_string()),
    }
}

/// F43: einmal fragen (über das Terminal, auch bei `curl | sh`), Antwort merken, einrichten oder Zeilen ausgeben
fn tastenkuerzel(home: &std::path::Path, ziel: &std::path::Path, erneut: bool) {
    let merker = home.join(".config/tippkraft/tastenkuerzel");
    let alt = std::fs::read_to_string(&merker).ok();
    let antwort = match (alt.as_deref().map(str::trim), erneut) {
        (Some("ja"), false) => return,
        (Some("nein"), false) => None,
        _ => frage_tastenkuerzel(),
    };
    let Some(ja) = antwort else { return tastenkuerzel_zeilen(home, ziel) };
    let _ = std::fs::create_dir_all(merker.parent().unwrap());
    let _ = std::fs::write(&merker, if ja { "ja" } else { "nein" });
    if !ja {
        return tastenkuerzel_zeilen(home, ziel);
    }
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let namen = |v: &[&str]| v.iter().map(|n| if *n == "pause" { "Mod+Alt+T" } else if i18n::aktuell() == Sprache::De { "Mod+Alt+Leertaste" } else { "Mod+Alt+Space" }).collect::<Vec<_>>().join(", ");
    match tippkraft::kuerzel::einrichten(env, home, &ziel.display().to_string(), &mut tippkraft::kuerzel::System) {
        Ok(e) => {
            if !e.eingerichtet.is_empty() {
                println!("{}", i18n::f(i18n::aktuell(), T::KuerzelEingerichtet, &[&namen(&e.eingerichtet)]));
            }
            if !e.belegt.is_empty() {
                println!("{}", i18n::f(i18n::aktuell(), T::KuerzelBelegt, &[&namen(&e.belegt)]));
            }
        }
        Err(grund) => {
            // nicht als "ja" merken, damit der nächste Lauf es erneut versucht
            let _ = std::fs::remove_file(&merker);
            println!("{}", i18n::f(i18n::aktuell(), T::KuerzelFehler, &[&grund]));
            tastenkuerzel_zeilen(home, ziel);
        }
    }
}

/// Ja/Nein vom Terminal. None: kein Terminal (z. B. Dienst, Test). TIPPKRAFT_ANSWER (y/n, alt: TIPPKRAFT_ANTWORT) ersetzt die Eingabe.
fn frage_tastenkuerzel() -> Option<bool> {
    use std::io::{BufRead, Write};
    let zeile = match std::env::var("TIPPKRAFT_ANSWER").or_else(|_| std::env::var("TIPPKRAFT_ANTWORT")) {
        Ok(a) => a,
        Err(_) => {
            let mut tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
            write!(tty, "\n{}", tr(T::KuerzelFrage)).ok()?;
            tty.flush().ok()?;
            let mut z = String::new();
            std::io::BufReader::new(tty).read_line(&mut z).ok()?;
            z
        }
    };
    let z = zeile.trim().to_lowercase();
    Some(z.is_empty() || z.starts_with('j') || z.starts_with('y'))
}

/// Bisheriger Weg (F22, F11, F36): Zeilen bzw. Weg in den Einstellungen zum Selbsteintragen
fn tastenkuerzel_zeilen(home: &std::path::Path, ziel: &std::path::Path) {
    if let Some(q) = tippkraft::fokus::erkennen(|k| std::env::var(k).ok().filter(|v| !v.is_empty())) {
        let (name, datei, zeilen) = tippkraft::fokus::tastenkuerzel(&q, &ziel.display().to_string(), home.join(".config/hypr/hyprland.lua").exists());
        if q == tippkraft::fokus::Quelle::X11 {
            // F36 AC-6: eigene Tastenkürzel liegen je Desktop woanders
            let de = i18n::aktuell() == Sprache::De;
            let weg = match std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase() {
                d if d.contains("XFCE") => if de { "Xfce: Einstellungen → Tastatur → Tastenkürzel für Anwendungen → Hinzufügen" } else { "Xfce: Settings → Keyboard → Application Shortcuts → Add" },
                _ => if de { "Cinnamon: Systemeinstellungen → Tastatur → Tastenkombinationen → Benutzerdefinierte Tastenkombination hinzufügen" } else { "Cinnamon: System Settings → Keyboard → Shortcuts → Add custom shortcut" },
            };
            println!("\n{}\n\n{zeilen}\n", i18n::f(i18n::aktuell(), T::TastenDesktop, &[&name, &weg]));
        } else if q == tippkraft::fokus::Quelle::Gnome {
            let weg = if i18n::aktuell() == Sprache::De { "Einstellungen → Tastatur → Tastenkürzel anzeigen und anpassen → Eigene Tastenkürzel" } else { "Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts" };
            println!("\n{}\n\n{zeilen}\n", i18n::f(i18n::aktuell(), T::TastenDesktop, &[&name, &weg]));
        } else if q == tippkraft::fokus::Quelle::Kde {
            // F11 AC-10: KDE hat keine Konfigurationsdatei dafür, also der Weg in den Systemeinstellungen
            let weg = if i18n::aktuell() == Sprache::De { "Systemeinstellungen → Tastatur → Kurzbefehle → Neu → Befehl oder Skript" } else { "System Settings → Keyboard → Shortcuts → Add New → Command or Script" };
            println!("\n{}\n\n{zeilen}\n", i18n::f(i18n::aktuell(), T::TastenDesktop, &[&name, &weg]));
        } else {
            println!("\n{}\n\n{zeilen}\n", i18n::f(i18n::aktuell(), T::Tastenkuerzel, &[&name, &datei]));
        }
    }
}

const RELEASES: &str = "https://github.com/emmgeede/tippkraft-desktop/releases/latest";
const INSTALLIEREN: &str = "curl -fsSL https://tippkraft.com/install.sh | sh";

fn status(pfade: &Pfade) -> Result<(), String> {
    let antwort = steuerung::senden(&pfade.socket, "status").ok_or(tr(T::LaeuftNicht))?;
    println!("{antwort}");
    // F11 AC-8, AC-12: was unter GNOME fehlt
    if tippkraft::uinput::sitzung(|k| std::env::var(k).ok().filter(|v| !v.is_empty())) == tippkraft::uinput::Sitzung::Gnome {
        if !tippkraft::gnome::aktiv() {
            println!("{}", tr(T::AusschlussGnome));
        }
        let erweiterung = std::process::Command::new("gnome-extensions").args(["list", "--enabled"]).output().map(|o| String::from_utf8_lossy(&o.stdout).contains("appindicator")).unwrap_or(true);
        if !erweiterung {
            println!("{}", tr(T::TrayGnome));
        }
    }
    // F21 AC-8: Hinweis aus dem zuletzt geladenen Stand
    let stand = std::fs::read_to_string(&pfade.stand).ok().and_then(|j| format::parse(&j).ok());
    if let Some(v) = stand.and_then(|s| s.desktop_version).filter(|v| format::neuer(v, env!("CARGO_PKG_VERSION"))) {
        let paket = std::env::current_exe().is_ok_and(|e| systemweit(&e));
        if paket {
            println!("{}", i18n::f(i18n::aktuell(), T::UpdatePaket, &[&v]));
        } else {
            println!("{}", i18n::f(i18n::aktuell(), T::UpdateStatus, &[&v, &INSTALLIEREN]));
        }
    }
    Ok(())
}

fn compositor() -> &'static str {
    use tippkraft::fokus::Quelle;
    match tippkraft::fokus::erkennen(|k| std::env::var(k).ok().filter(|v| !v.is_empty())) {
        Some(Quelle::Niri(_)) => "niri",
        Some(Quelle::Sway(_)) => "sway",
        Some(Quelle::Hyprland(_)) => "hyprland",
        Some(Quelle::Kde) => "kde",
        Some(Quelle::Gnome) => "gnome",
        Some(Quelle::X11) => "x11",
        None => "unknown",
    }
}

fn ausgabeweg(sitzung: tippkraft::uinput::Sitzung) -> &'static str {
    if sitzung == tippkraft::uinput::Sitzung::Wlroots { "wayland" } else { "uinput" }
}

/// #260: aktives Konto nur als Nummer, nie die E-Mail
fn konto_info(pfade: &Pfade) -> String {
    let k = sync::konten_laden(pfade);
    match sync::aktiv_index(pfade, &k) {
        Some(i) => format!("{} of {}", i + 1, k.len()),
        None => format!("none of {}", k.len()),
    }
}

/// Kopf der Exportdatei: Version, Umgebung, Status wie `tippkraft status` (#260 AC-5)
fn export_kopf(status: &str, konto: &str) -> String {
    let env = |k: &str| Wert::name(&std::env::var(k).unwrap_or_default());
    let sitzung = tippkraft::uinput::sitzung(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    format!(
        "tippkraft {} support log\ncreated: {}\ndesktop: {}, session_type: {}, compositor: {}, output: {}\naccount: {konto}\nstatus: {status}\n\nContains events, times and errors only. No keystrokes, snippet contents, popup values, clipboard, window titles, email addresses or tokens.",
        env!("CARGO_PKG_VERSION"),
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z"),
        env("XDG_CURRENT_DESKTOP"),
        env("XDG_SESSION_TYPE"),
        compositor(),
        ausgabeweg(sitzung),
    )
}

fn protokoll_datei(kopf: &str) -> Result<PathBuf, String> {
    protokoll::leeren();
    let inhalt = protokoll::export(&protokoll::verzeichnis(), kopf, tr(T::ProtokollLeer));
    protokoll::speichern(&protokoll::download_ordner(), &inhalt, chrono::Local::now()).map_err(|e| e.to_string())
}

/// `tippkraft logs [--print]`: liest die Dateien direkt, braucht keinen laufenden Daemon (#260 AC-6)
fn logs(pfade: &Pfade, args: &[String]) -> Result<(), String> {
    let status = || steuerung::senden(&pfade.socket, "status").unwrap_or_else(|| tr(T::LaeuftNicht).into());
    match args.first().map(String::as_str) {
        Some("--help" | "-h" | "hilfe") => println!("{}", tr(T::LogsHilfe)),
        Some("--print") => print!("{}", protokoll::export(&protokoll::verzeichnis(), &export_kopf(&status(), &konto_info(pfade)), tr(T::ProtokollLeer))),
        None => println!("{}", protokoll_datei(&export_kopf(&status(), &konto_info(pfade)))?.display()),
        Some(_) => return Err(tr(T::LogsHilfe).into()),
    }
    Ok(())
}

/// Tray: Datei speichern, Ordner und Mailentwurf öffnen, Pfad immer als Benachrichtigung (auch ohne xdg-open/Mailprogramm)
fn protokoll_senden(kopf: &str) {
    match protokoll_datei(kopf) {
        Ok(pfad) => {
            protokoll!(Info, "log_exported", via = "tray");
            let oeffnen = std::env::var("TIPPKRAFT_BROWSER").unwrap_or_else(|_| "xdg-open".into());
            let name = pfad.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some(ordner) = pfad.parent() {
                let _ = std::process::Command::new(&oeffnen).arg(ordner).spawn();
            }
            let s = i18n::aktuell();
            let mail = format!(
                "mailto:support@tippkraft.com?subject={}&body={}",
                protokoll::url_kodieren(&i18n::f(s, T::MailBetreff, &[&env!("CARGO_PKG_VERSION")])),
                protokoll::url_kodieren(&i18n::f(s, T::MailText, &[&name]))
            );
            let _ = std::process::Command::new(&oeffnen).arg(mail).spawn();
            benachrichtigen(&i18n::f(s, T::ProtokollGespeichert, &[&protokoll::ohne_home(&pfad.display().to_string())]));
        }
        Err(e) => {
            protokoll!(Fehler, "log_export_failed", error = Wert::fehler(&e));
            benachrichtigen(&i18n::f(i18n::aktuell(), T::ProtokollFehler, &[&e]));
        }
    }
}

fn pause(pfade: &Pfade) -> Result<(), String> {
    let antwort = steuerung::senden(&pfade.socket, "pause").ok_or(tr(T::LaeuftNicht))?;
    let text = format!("tippkraft {antwort}");
    println!("{text}");
    benachrichtigen(&text);
    Ok(())
}

/// Vom Paketmanager installiert (AUR, .deb, RPM): nicht nach ~/.local/bin kopieren, sonst kämen Paket-Updates nie an
fn systemweit(exe: &std::path::Path) -> bool {
    exe.starts_with("/usr/")
}

fn unit(exe: &std::path::Path) -> String {
    let pfad = if systemweit(exe) { exe.display().to_string() } else { "%h/.local/bin/tippkraft".into() };
    format!("[Unit]
Description=tippkraft Textexpander
PartOf=graphical-session.target
After=graphical-session.target

[Service]
ExecStart={} run
# Exit 0 (Notausschalter) startet nicht neu, Exit 3 (Watchdog) und Abstürze schon
Restart=on-failure
RestartSec=2

[Install]
WantedBy=graphical-session.target
", pfad)
}

/// Chrome übergibt dem Host den Origin der Erweiterung, Firefox Manifestpfad und Add-on-ID; `native-host` ist für Tests.
fn als_host(args: &[String]) -> bool {
    args.first().is_some_and(|a| a == "native-host" || a.starts_with("chrome-extension://")) || args.get(1).is_some_and(|a| a == "browser@tippkraft.com")
}

fn native_host(socket: &std::path::Path) {
    // Der Browser kann stdin offen halten, ohne etwas zu schicken.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(5));
        std::process::exit(0);
    });
    let _ = tippkraft::browser::host(&mut std::io::stdin().lock(), &mut std::io::stdout().lock(), |befehl| steuerung::senden_binnen(socket, befehl, Duration::from_secs(1)));
}

fn manifeste_schreiben(home: &std::path::Path, exe: &std::path::Path) {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    tippkraft::browser::manifeste_schreiben(home, &config, exe);
}

fn einrichten(args: &[String]) -> Result<(), String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME nicht gesetzt")?);
    let quelle = std::env::current_exe().map_err(|e| e.to_string())?;
    let ziel = if systemweit(&quelle) { quelle.clone() } else { home.join(".local/bin/tippkraft") };
    if quelle != ziel {
        std::fs::create_dir_all(ziel.parent().unwrap()).map_err(|e| e.to_string())?;
        // über temporäre Datei + rename, damit auch eine laufende alte Version ersetzt werden kann
        let tmp = ziel.with_extension("neu");
        std::fs::copy(&quelle, &tmp).and_then(|_| std::fs::rename(&tmp, &ziel)).map_err(|e| format!("{}: {e}", ziel.display()))?;
    }
    let unit_datei = home.join(".config/systemd/user/tippkraft.service");
    std::fs::create_dir_all(unit_datei.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&unit_datei, unit(&ziel)).map_err(|e| e.to_string())?;
    let systemctl = std::env::var("TIPPKRAFT_SYSTEMCTL").unwrap_or_else(|_| "systemctl".into());
    for args in [&["--user", "daemon-reload"][..], &["--user", "enable", "tippkraft.service"], &["--user", "restart", "tippkraft.service"]] {
        let ok = std::process::Command::new(&systemctl).args(args).status().map_err(|e| e.to_string())?.success();
        if !ok {
            return Err(format!("systemctl {} fehlgeschlagen", args.join(" ")));
        }
    }
    let starter_start = home.join(".local/share/applications/tippkraft-starten.desktop");
    std::fs::create_dir_all(starter_start.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&starter_start, "[Desktop Entry]\nType=Application\nName=Start tippkraft\nName[de]=tippkraft starten\nComment=Start the text expander\nComment[de]=Textexpander starten\nExec=systemctl --user start tippkraft.service\nIcon=input-keyboard\nTerminal=false\nCategories=Utility;\n").map_err(|e| e.to_string())?;
    // F36: Xfce und andere X11-Sitzungen starten graphical-session.target nicht, dort startet der Autostart den Dienst
    if tippkraft::uinput::sitzung(|k| std::env::var(k).ok().filter(|v| !v.is_empty())) == tippkraft::uinput::Sitzung::X11 {
        let autostart = home.join(".config/autostart/tippkraft.desktop");
        std::fs::create_dir_all(autostart.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&autostart, "[Desktop Entry]\nType=Application\nName=tippkraft\nExec=systemctl --user start tippkraft.service\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n").map_err(|e| e.to_string())?;
    }
    manifeste_schreiben(&home, &ziel);
    let starter = home.join(".local/share/applications/tippkraft-verbinden.desktop");
    std::fs::create_dir_all(starter.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&starter, format!("[Desktop Entry]\nType=Application\nName=Connect tippkraft\nName[de]=tippkraft verbinden\nComment=Connect the desktop app to your tippkraft account\nComment[de]=Desktop-App mit dem tippkraft-Konto verbinden\nExec={} connect\nIcon=input-keyboard\nTerminal=false\nCategories=Utility;\n", ziel.display())).map_err(|e| e.to_string())?;
    println!("{}", i18n::f(i18n::aktuell(), T::Eingerichtet, &[&ziel.display()]));
    // F43: Tastenkürzel nach einmaliger Rückfrage einrichten, sonst wie bisher zum Kopieren ausgeben
    tastenkuerzel(&home, &ziel, args.iter().any(|a| a == "--shortcuts" || a == "--tastenkuerzel"));
    if tippkraft::uinput::sitzung(|k| std::env::var(k).ok().filter(|v| !v.is_empty())) == tippkraft::uinput::Sitzung::Gnome {
        let _ = tippkraft::gnome::installieren(&home);
        if !tippkraft::gnome::aktiv() {
            println!("{}", tr(T::AusschlussGnome));
        }
        println!("{}\n", tr(T::TrayGnome));
    }
    let pfade = Pfade::aus_umgebung();
    if Zugang::laden(&pfade.zugang).is_some() {
        println!("{}", tr(T::SchonVerbunden));
        return Ok(());
    }
    verbinden(&pfade, &[])
}

fn stand_laden(pfad: &PathBuf) -> Stand {
    match std::fs::read_to_string(pfad) {
        // Parse-Fehler von serde zitieren Werte aus der Datei, deshalb ohne Fehlertext (#260 AC-3)
        Ok(json) => format::parse(&json).unwrap_or_else(|_| {
            protokoll!(Fehler, "state_invalid");
            Stand::default()
        }),
        Err(_) => Stand::default(),
    }
}

/// Übernommen werden nur reine Tastaturen. Mäuse mit Tasten (z. B. MX Master) haben Achsen,
/// deren Bewegungen die Weitergabe nicht durchreicht, sie würden sonst einfrieren.
fn tastatur_ohne_achsen(name: Option<&str>, keys: Option<&evdev::AttributeSetRef<KeyCode>>, hat_achsen: bool) -> bool {
    name != Some(WEITERGABE_NAME)
        && !hat_achsen
        && keys.is_some_and(|k| k.contains(KeyCode::KEY_A) && k.contains(KeyCode::KEY_Z) && k.contains(KeyCode::KEY_ENTER))
}

fn ist_tastatur(d: &Device) -> bool {
    let achsen = d.supported_relative_axes().is_some_and(|r| r.iter().next().is_some()) || d.supported_absolute_axes().is_some_and(|a| a.iter().next().is_some());
    tastatur_ohne_achsen(d.name(), d.supported_keys(), achsen)
}

fn ist_zeiger(d: &Device) -> bool {
    d.supported_keys().is_some_and(|k| k.contains(KeyCode::BTN_LEFT) || k.contains(KeyCode::BTN_TOUCH))
}

/// EVIOCGRAB auf einem dupliziertem fd (teilt sich die Übernahme mit dem Gerät im Lese-Thread)
fn greifen(fd: &OwnedFd, an: bool) -> std::io::Result<()> {
    const EVIOCGRAB: rustix::ioctl::Opcode = rustix::ioctl::opcode::write::<i32>(b'E', 0x90);
    // SAFETY: EVIOCGRAB erwartet den Wert direkt als Argument, keinen Zeiger
    unsafe { rustix::ioctl::ioctl(fd, rustix::ioctl::IntegerSetter::<EVIOCGRAB>::new_usize(an as usize)) }.map_err(Into::into)
}

/// Ist an der Tastatur gerade eine Taste gedrückt? Fragt den Kernel (EVIOCGKEY), nicht die eigene Zählung,
/// die nach verpassten Ereignissen eine Taste für immer als gedrückt führen kann.
fn taste_gedrueckt(fd: &OwnedFd) -> bool {
    const EVIOCGKEY: rustix::ioctl::Opcode = rustix::ioctl::opcode::read::<[u8; 96]>(b'E', 0x18);
    // SAFETY: EVIOCGKEY schreibt höchstens 96 Bytes (KEY_MAX = 0x2ff) in den Puffer
    match unsafe { rustix::ioctl::ioctl(fd, rustix::ioctl::Getter::<EVIOCGKEY, [u8; 96]>::new()) } {
        Ok(bits) => bits.iter().any(|b| *b != 0),
        Err(_) => false,
    }
}

/// Übernimmt die Tastatur erst, wenn keine Taste mehr gedrückt ist, sonst bleibt eine Taste "hängen"
fn uebernehmen(d: &mut Device) -> std::io::Result<()> {
    let ende = Instant::now() + Duration::from_secs(5);
    while d.get_key_state()?.iter().next().is_some() && Instant::now() < ende {
        std::thread::sleep(Duration::from_millis(20));
    }
    d.grab()
}

fn lesen(mut d: Device, tx: Sender<Ereignis>, tastatur: bool) {
    std::thread::spawn(move || {
        loop {
            let Ok(events) = d.fetch_events() else { return };
            for ev in events {
                if ev.event_type() != EventType::KEY {
                    continue;
                }
                let key = KeyCode::new(ev.code());
                let e = if tastatur {
                    Ereignis::Taste { key, wert: ev.value() }
                } else if ev.value() == 1 {
                    Ereignis::Klick
                } else {
                    continue;
                };
                if tx.send(e).is_err() {
                    return;
                }
            }
        }
    });
}

fn ist_modifier(k: KeyCode) -> bool {
    use KeyCode as K;
    matches!(k, K::KEY_LEFTSHIFT | K::KEY_RIGHTSHIFT | K::KEY_LEFTCTRL | K::KEY_RIGHTCTRL | K::KEY_LEFTALT | K::KEY_RIGHTALT | K::KEY_LEFTMETA | K::KEY_RIGHTMETA | K::KEY_CAPSLOCK)
}

/// Übersetzt einen Tastendruck in eine Engine-Eingabe. `None`: Puffer nicht anfassen (reine Modifier).
fn klassifizieren(key: KeyCode, state: &xkb::State) -> Option<Eingabe> {
    use KeyCode as K;
    if ist_modifier(key) {
        return None;
    }
    let mod_aktiv = |m: &str| state.mod_name_is_active(m, xkb::STATE_MODS_EFFECTIVE);
    if mod_aktiv(xkb::MOD_NAME_CTRL) || mod_aktiv(xkb::MOD_NAME_ALT) || mod_aktiv(xkb::MOD_NAME_LOGO) {
        return Some(Eingabe::Zuruecksetzen);
    }
    Some(match key {
        K::KEY_SPACE => Eingabe::Leertaste,
        K::KEY_ENTER | K::KEY_KPENTER => Eingabe::Enter,
        K::KEY_TAB if mod_aktiv(xkb::MOD_NAME_SHIFT) => Eingabe::Zuruecksetzen,
        K::KEY_TAB => Eingabe::Tab,
        K::KEY_BACKSPACE => Eingabe::Backspace,
        _ => {
            let s = state.key_get_utf8(xkb::Keycode::new(key.code() as u32 + 8));
            let mut cs = s.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) if !c.is_control() => Eingabe::Zeichen(c),
                // Navigation, Funktionstasten, Dead Keys: Position unklar
                _ => Eingabe::Zuruecksetzen,
            }
        }
    })
}

fn xkb_state(keymap: &str) -> Result<xkb::State, String> {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let km = xkb::Keymap::new_from_string(&ctx, keymap.to_string(), xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS).ok_or("Keymap des Compositors nicht lesbar")?;
    Ok(xkb::State::new(&km))
}

/// Ersetzung ausgeben: Niri/Sway/Hyprland über virtual-keyboard, GNOME/KDE über uinput (F11)
#[allow(clippy::too_many_arguments)]
fn ausgeben(
    wl: Option<&mut wayland::Wayland>,
    sitzung: tippkraft::uinput::Sitzung,
    state: &xkb::State,
    weitergabe: Option<&mut VirtualDevice>,
    ablage: &mut dyn tippkraft::uinput::Zwischenablage,
    loeschen: usize,
    aktionen: &[format::Aktion],
    verzoegerung: Duration,
    lebt: &dyn Fn(),
) -> Result<(), String> {
    use tippkraft::uinput::{Fremd, Sitzung, aktuelles_layout, ausfuehren, ohne_html, plan};
    // F10 AC-13: ohne Zwischenablage den reinen Text tippen
    let ersatz;
    let aktionen = if ablage.vorhanden() {
        aktionen
    } else {
        ersatz = ohne_html(aktionen);
        &ersatz[..]
    };
    if let Some(wl) = wl.filter(|_| sitzung == Sitzung::Wlroots) {
        // F10: formatierte Abschnitte über die Zwischenablage, dazwischen normal tippen
        let mut loeschen = loeschen;
        for teil in aktionen.chunk_by(|a, b| matches!(a, Aktion::Html { .. }) == matches!(b, Aktion::Html { .. })) {
            if let [Aktion::Html { .. }, ..] = teil {
                for a in teil {
                    if let Aktion::Html { html, text } = a {
                        ablage.setzen_html(html, text, lebt)?;
                        wl.tippen(loeschen, std::slice::from_ref(a), verzoegerung, lebt)?;
                        loeschen = 0;
                        // Die App holt den Inhalt asynchron ab. ponytail: feste Wartezeit wie bei uinput
                        std::thread::sleep(Duration::from_millis(150));
                        ablage.zuruecksetzen(lebt);
                    }
                }
            } else {
                wl.tippen(loeschen, teil, verzoegerung, lebt)?;
                loeschen = 0;
            }
        }
        return Ok(());
    }
    let dev = weitergabe.ok_or("keine uinput-Tastatur")?;
    let km = state.get_keymap();
    let layout = aktuelles_layout(sitzung);
    let schritte = plan(&km, layout, loeschen, aktionen, if matches!(sitzung, Sitzung::Kde | Sitzung::X11) { Fremd::Einfuegen } else { Fremd::Unicode });
    ausfuehren(&schritte, &km, layout, &mut |code, wert| drop(dev.emit(&[InputEvent::new(EventType::KEY.0, code, wert)])), ablage, verzoegerung, lebt)
}

fn jetzt_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

struct Optionen {
    geraete: Vec<PathBuf>,
    trocken: bool,
    verzoegerung: Duration,
}

fn optionen(args: &[String], pfade: &mut Pfade) -> Result<Optionen, String> {
    let mut o = Optionen { geraete: vec![], trocken: false, verzoegerung: Duration::from_millis(1) };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            // Englische Namen, die deutschen bleiben als Alias für ältere Skripte und Units
            "--state" | "--stand" => pfade.stand = it.next().ok_or("--state needs a path")?.into(),
            "--device" | "--geraet" => o.geraete.push(it.next().ok_or("--device needs a path")?.into()),
            "--delay" | "--verzoegerung" => o.verzoegerung = Duration::from_millis(it.next().and_then(|v| v.parse().ok()).ok_or("--delay needs milliseconds")?),
            "--dry-run" | "--trocken" => o.trocken = true,
            _ => return Err(format!("{a}?\n\n{}", tr(T::Hilfe))),
        }
    }
    Ok(o)
}

fn run(args: &[String], mut pfade: Pfade) -> Result<(), String> {
    let o = optionen(args, &mut pfade)?;
    let (tx, rx) = mpsc::channel::<Ereignis>();

    // Zuerst den Steuer-Socket: läuft schon ein Daemon, keine Tastatur anfassen
    let (steuer_tx, steuer_rx) = mpsc::channel::<(String, Sender<String>)>();
    steuerung::lauschen(&pfade.socket, steuer_tx)?;
    // #260: erst jetzt, ein zweiter Daemon (Socket belegt) schreibt nicht ins Protokoll
    protokoll::starten(protokoll::verzeichnis());
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for (befehl, antwort) in steuer_rx {
                let e = if befehl.starts_with("browser-da ") { Ereignis::BrowserDa(befehl, Instant::now(), antwort) } else { Ereignis::Steuerung(befehl, antwort) };
                if tx.send(e).is_err() {
                    return;
                }
            }
        });
    }

    // F11: GNOME/KDE haben kein virtual-keyboard, dort tippt tippkraft über die uinput-Tastatur
    let sitzung = tippkraft::uinput::sitzung(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    // F36: unter X11 gibt es keine Wayland-Verbindung, Keymap kommt aus X11
    let x11 = sitzung == tippkraft::uinput::Sitzung::X11;
    let mut wl = if x11 { None } else { Some(wayland::Wayland::verbinden(!o.trocken && sitzung == tippkraft::uinput::Sitzung::Wlroots)?) };
    let mut ablage: Box<dyn tippkraft::uinput::Zwischenablage> = match sitzung {
        tippkraft::uinput::Sitzung::Kde if !o.trocken => Box::new(tippkraft::ablage::KdeAblage::starten()?),
        tippkraft::uinput::Sitzung::X11 if !o.trocken => Box::new(tippkraft::x11::X11Ablage::starten()?),
        // F10: Niri, Sway, Hyprland über ext-data-control, GNOME über die X11-Zwischenablage von Xwayland.
        // Fehlt sie, tippen formatierte Bausteine den reinen Text (AC-13).
        tippkraft::uinput::Sitzung::Wlroots | tippkraft::uinput::Sitzung::Gnome if !o.trocken => {
            let a: Result<Box<dyn tippkraft::uinput::Zwischenablage>, String> = if sitzung == tippkraft::uinput::Sitzung::Gnome {
                tippkraft::x11::X11Ablage::starten().map(|a| Box::new(a) as _)
            } else {
                tippkraft::ablage::KdeAblage::starten().map(|a| Box::new(a) as _)
            };
            a.unwrap_or_else(|e| {
                protokoll!(Warnung, "clipboard_unavailable", error = Wert::fehler(&e));
                Box::new(tippkraft::uinput::KeineAblage)
            })
        }
        _ => Box::new(tippkraft::uinput::KeineAblage),
    };
    let mut state = match wl.as_mut() {
        Some(wl) => {
            wl.zustand.neu = false;
            xkb_state(wl.zustand.keymap.as_deref().unwrap_or_default())?
        }
        None => xkb_state(&tippkraft::x11::keymap()?)?,
    };

    let start = stand_laden(&pfade.stand);
    i18n::setzen(Sprache::fuer(start.sprache.as_deref()));
    let mut engine = Engine::new(start);
    // Browser-Erweiterung: in Browsern, in denen sie aktiv ist, ersetzt nur sie (einmal pro Minute neu prüfen),
    // außer sie hat sich über Native Messaging gemeldet (Desktop-Vorrang).
    let heim = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut browser_aktiv = tippkraft::browser::mit_erweiterung(&heim);
    let mut browser_meldungen: std::collections::HashMap<&'static str, tippkraft::browser::Zeit> = Default::default();
    let mut nachgegeben = browser_aktiv.clone();
    engine.browser(nachgegeben.clone());
    let mut browser_pruefung = Instant::now();
    // Tests mit --device laufen mit dem echten HOME und sollen dort keine Manifeste hinterlassen.
    if o.geraete.is_empty() {
        match std::env::current_exe() {
            Ok(exe) => manifeste_schreiben(&heim, &exe),
            Err(_) => protokoll!(Warnung, "nm_manifest_failed", browser = "all"),
        }
    }
    let mut stand_zeit = std::fs::metadata(&pfade.stand).and_then(|m| m.modified()).ok();

    // Geräte: mit --geraet nur diese (Tests), sonst alle Tastaturen übernehmen und Zeiger nur lesen
    let mut tasten: AttributeSet<KeyCode> = AttributeSet::new();
    let mut griffe: Vec<OwnedFd> = vec![];
    let mut tastaturen: Vec<String> = vec![];
    let geraete: Vec<(Device, bool)> = if o.geraete.is_empty() {
        evdev::enumerate()
            .filter_map(|(_, d)| if ist_tastatur(&d) { Some((d, true)) } else if ist_zeiger(&d) { Some((d, false)) } else { None })
            .collect()
    } else {
        o.geraete.iter().map(|p| Device::open(p).map(|d| (d, true)).map_err(|e| format!("{}: {e}", p.display()))).collect::<Result<_, _>>()?
    };
    if sitzung != tippkraft::uinput::Sitzung::Wlroots {
        // Ausgabe braucht Umschalt, AltGr, Strg, Einfg und den ganzen Tastenblock, egal welche Tastatur dran ist
        for c in (1..128).chain([tippkraft::uinput::EINFG]) {
            tasten.insert(KeyCode::new(c));
        }
    }
    for (mut d, tastatur) in geraete {
        if tastatur {
            for k in d.supported_keys().map(|k| k.iter().collect::<Vec<_>>()).unwrap_or_default() {
                tasten.insert(k);
            }
            uebernehmen(&mut d).map_err(|e| format!("Tastatur {} nicht übernehmbar: {e}", d.name().unwrap_or("?")))?;
            griffe.push(d.as_fd().try_clone_to_owned().map_err(|e| e.to_string())?);
            tastaturen.push(d.name().unwrap_or("?").to_string());
        }
        lesen(d, tx.clone(), tastatur);
    }
    if griffe.is_empty() {
        return Err("Keine Tastatur gefunden (Gruppe input?)".into());
    }
    // Fenster im Fokus laut Watcher (Niri, Sway, Hyprland, KDE, GNOME, X11); bleibt leer ohne Watcher (--device, unbekannter Compositor).
    // Die Watcher melden nur die app_id, keine Fenster-ID: zwei Fenster derselben App sind nicht unterscheidbar.
    let aktuelle_app: std::sync::Arc<std::sync::Mutex<Option<String>>> = Default::default();
    let fokus_beobachtet = o.geraete.is_empty() && tippkraft::fokus::erkennen(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).is_some();
    let mut weitergabe = if o.trocken {
        None
    } else {
        Some(VirtualDevice::builder().and_then(|b| b.name(WEITERGABE_NAME).with_keys(&tasten)).and_then(|b| b.build()).map_err(|e| format!("uinput nicht nutzbar: {e}"))?)
    };

    if o.geraete.is_empty() {
        let tx = tx.clone();
        // F22: Niri, Sway oder Hyprland, mit Neuverbindung
        let aktuell = aktuelle_app.clone();
        std::thread::spawn(move || {
            tippkraft::fokus::dauerhaft(|app| {
                *aktuell.lock().unwrap() = app.clone();
                drop(tx.send(Ereignis::Fokus(app)))
            })
        });
    }
    {
        let tx = tx.clone();
        let pfade = Pfade { zugang: pfade.zugang.clone(), konten: pfade.konten.clone(), stand: pfade.stand.clone(), socket: pfade.socket.clone() };
        std::thread::spawn(move || sync::schleife(&pfade, |m| drop(tx.send(Ereignis::Sync(m)))));
    }

    // #263: lokale Einstellungen neben zugang.json, werden nicht synchronisiert
    let einstellungen_pfad = pfade.zugang.with_file_name("einstellungen.json");
    let mut einstellungen = tippkraft::einstellungen::Einstellungen::laden(&einstellungen_pfad);

    // Tray-Icon (F13). In Tests mit --geraet nur auf ausdrücklichen Wunsch.
    let tray = if o.geraete.is_empty() || std::env::var_os("TIPPKRAFT_TRAY").is_some() {
        use ksni::blocking::TrayMethods;
        let tx = tx.clone();
        let t = tippkraft::tray::Tray {
            zustand: tippkraft::tray::TrayZustand { pausiert: false, verbindung: Verbindung::NichtAngemeldet, anzahl: engine.anzahl(), server: String::new(), sprache: i18n::aktuell(), update: None, konten: Vec::new(), vorbelegen: einstellungen.abfragen_vorbelegen, letzte_app: None },
            senden: Box::new(move |a| drop(tx.send(Ereignis::Tray(a)))),
        };
        // Dienst startet oft vor der DMS-Leiste: dann warten, bis der Watcher da ist, statt aufzugeben
        t.assume_sni_available(true).spawn().map_err(|e| protokoll!(Warnung, "tray_unavailable", error = Wert::fehler(&e))).ok()
    } else {
        None
    };
    let mut tray_zustand = None;

    // Watchdog: hängt die Hauptschleife, Prozess beenden. Der Kernel gibt die Tastaturen dann frei.
    let herzschlag = Arc::new(AtomicU64::new(jetzt_ms()));
    {
        let herzschlag = herzschlag.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            if haengt(jetzt_ms().saturating_sub(herzschlag.load(Ordering::Relaxed))) {
                protokoll!(Fehler, "watchdog_exit", stalled_ms = jetzt_ms().saturating_sub(herzschlag.load(Ordering::Relaxed)));
                protokoll::leeren();
                std::process::exit(3);
            }
        });
    }
    let test_haengen = std::env::var_os("TIPPKRAFT_TEST_HAENGEN").is_some();

    eprintln!("tippkraft: bereit ({} Tastatur(en), {})", griffe.len(), if o.trocken { "trocken" } else { "aktiv" });
    // #260 AC-2: Umgebung beim Start
    let env = |k: &str| Wert::name(&std::env::var(k).unwrap_or_default());
    let ausgabe = if o.trocken { "dry_run" } else { ausgabeweg(sitzung) };
    protokoll!(Info, "start", version = env!("CARGO_PKG_VERSION"), desktop = env("XDG_CURRENT_DESKTOP"), session_type = env("XDG_SESSION_TYPE"), compositor = compositor(), output = ausgabe, clipboard = ablage.vorhanden(), focus_watcher = fokus_beobachtet, keyboards = griffe.len());
    for name in &tastaturen {
        protokoll!(Info, "keyboard", name = Wert::name(name));
    }
    let mut gedrueckt: HashSet<KeyCode> = HashSet::new();
    let mut weitergegeben: HashSet<KeyCode> = HashSet::new();
    let mut zurueckgehalten: HashSet<KeyCode> = HashSet::new();
    let mut popup_ziel: Option<String> = None;
    let mut letzte_pruefung = Instant::now();
    let mut verbindung = Verbindung::NichtAngemeldet;
    let mut update: Option<String> = None; // F21: neuere Version laut Server
    let mut letzte_app: Option<String> = None;
    let mut pausiert = false;
    let mut greifen_ausstehend = false;

    loop {
        herzschlag.store(jetzt_ms(), Ordering::Relaxed);
        if let Some(wl) = wl.as_mut() {
            wl.pumpen();
            if wl.zustand.neu {
                wl.zustand.neu = false;
                if let Some(km) = &wl.zustand.keymap {
                    state = xkb_state(km)?;
                }
            }
        }
        // Fortsetzen erst, wenn keine Taste mehr gedrückt ist (sonst bleiben z. B. Mod+Alt hängen)
        // Fortsetzen: echter Tastenzustand entscheidet, die Zählung wird danach neu aufgebaut
        if greifen_ausstehend && !griffe.iter().any(taste_gedrueckt) {
            gedrueckt.clear();
            for g in &griffe {
                let _ = greifen(g, true);
            }
            greifen_ausstehend = false;
            pausiert = false;
        }
        if let Some(t) = &tray {
            let z = tippkraft::tray::TrayZustand {
                pausiert: pausiert || greifen_ausstehend,
                verbindung,
                anzahl: engine.anzahl(),
                server: Zugang::laden(&pfade.zugang).map(|z| z.server).unwrap_or_default(),
                sprache: i18n::aktuell(),
                update: update.clone(),
                konten: {
                    let k = sync::konten_laden(&pfade);
                    let a = sync::aktiv_index(&pfade, &k);
                    k.iter().enumerate().map(|(i, z)| (z.name(), a == Some(i))).collect()
                },
                vorbelegen: einstellungen.abfragen_vorbelegen,
                letzte_app: letzte_app.clone(),
            };
            if tray_zustand.as_ref() != Some(&z) {
                t.update(|t| t.zustand = z.clone());
                tray_zustand = Some(z);
            }
        }
        if browser_pruefung.elapsed() > Duration::from_secs(60) {
            browser_pruefung = Instant::now();
            browser_aktiv = tippkraft::browser::mit_erweiterung(&heim);
        }
        if letzte_pruefung.elapsed() > Duration::from_secs(1) {
            letzte_pruefung = Instant::now();
            // F11: auf GNOME/KDE kennt nur die Sitzung das aktive Layout, also abgleichen (Umschalter bleiben erhalten)
            if sitzung != tippkraft::uinput::Sitzung::Wlroots {
                let l = tippkraft::uinput::aktuelles_layout(sitzung);
                if l != state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE) {
                    let m = |t| state.serialize_mods(t);
                    let (d, la, lo) = (m(xkb::STATE_MODS_DEPRESSED), m(xkb::STATE_MODS_LATCHED), m(xkb::STATE_MODS_LOCKED));
                    state.update_mask(d, la, lo, 0, 0, l);
                }
            }
            let zeit = std::fs::metadata(&pfade.stand).and_then(|m| m.modified()).ok();
            if zeit != stand_zeit {
                stand_zeit = zeit;
                let s = stand_laden(&pfade.stand);
                i18n::setzen(Sprache::fuer(s.sprache.as_deref()));
                engine.stand(s);
            }
        }

        let ereignis = rx.recv_timeout(Duration::from_millis(200));
        // erst nach dem Empfang, damit jede Taste nach dem Stand zu ihrem Zeitpunkt entschieden wird
        let neu = tippkraft::browser::nachgeben(&browser_aktiv, &browser_meldungen, tippkraft::browser::jetzt());
        if neu != nachgegeben {
            for f in tippkraft::browser::FAMILIEN {
                let in_familie = |l: &[String]| l.iter().any(|a| tippkraft::browser::familie(a) == Some(*f));
                if in_familie(&neu) != in_familie(&nachgegeben) {
                    protokoll!(Info, "browser_handover", browser = *f, to = if in_familie(&neu) { "extension" } else { "desktop" });
                }
            }
            engine.browser(neu.clone());
            nachgegeben = neu;
        }
        let ereignis = match ereignis {
            Ok(e) => e,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err("Alle Eingabegeräte sind weg".into()),
        };
        let (key, wert) = match ereignis {
            Ereignis::Klick => {
                engine.eingabe(Eingabe::Zuruecksetzen);
                continue;
            }
            Ereignis::Fokus(app) => {
                protokoll!(Info, "focus", app = Wert::app(app.as_deref()));
                tippkraft::uinput::STRG_V.store(tippkraft::uinput::strg_v_fuer(app.as_deref()), std::sync::atomic::Ordering::Relaxed);
                engine.fokus(app.as_deref());
                if let Some(a) = app.as_deref().filter(|a| tippkraft::tray::fremde_app(a)) {
                    letzte_app = Some(a.to_string());
                }
                continue;
            }
            Ereignis::Sync(sync::Meldung::Verbindung(v)) => {
                if v != verbindung {
                    protokoll!(Info, "sync_state", state = protokoll::verbindung(v));
                }
                verbindung = v;
                continue;
            }
            Ereignis::Sync(sync::Meldung::Stand(s)) => {
                protokoll!(Info, "sync_snapshot", snippets = s.bausteine.len());
                i18n::setzen(Sprache::fuer(s.sprache.as_deref()));
                update = s.desktop_version.clone().filter(|v| tippkraft::format::neuer(v, env!("CARGO_PKG_VERSION")));
                engine.stand(s);
                stand_zeit = std::fs::metadata(&pfade.stand).and_then(|m| m.modified()).ok();
                continue;
            }
            Ereignis::BrowserDa(befehl, eingang, antwort) => {
                let familie = befehl.strip_prefix("browser-da ").and_then(tippkraft::browser::familie_name);
                // Der Host wartet nur 1 s; eine spätere Zusage käme nie an, die Erweiterung ersetzt dann selbst.
                let da = verbindung == Verbindung::Verbunden && stand_zeit.is_some() && eingang.elapsed() < Duration::from_millis(900);
                if let Some(f) = familie {
                    if da {
                        tippkraft::browser::melden(&mut browser_meldungen, f, tippkraft::browser::jetzt());
                    } else {
                        browser_meldungen.remove(f);
                    }
                }
                let _ = antwort.send(if da && familie.is_some() { "ja" } else { "nein" }.into());
                continue;
            }
            Ereignis::Steuerung(befehl, antwort) => {
                let text = match befehl.as_str() {
                    "pause" if pausiert || greifen_ausstehend => {
                        greifen_ausstehend = true;
                        protokoll!(Info, "pause", paused = false);
                        tr(T::Aktiv).to_string()
                    }
                    "pause" => {
                        // Tasten, die über die Weitergabe gedrückt sind, dort loslassen, sonst hängen sie im Compositor
                        if let Some(w) = &mut weitergabe {
                            for k in weitergegeben.drain() {
                                let _ = w.emit(&[InputEvent::new(EventType::KEY.0, k.code(), 0)]);
                            }
                        }
                        for g in &griffe {
                            let _ = greifen(g, false);
                        }
                        engine.eingabe(Eingabe::Zuruecksetzen);
                        pausiert = true;
                        protokoll!(Info, "pause", paused = true);
                        tr(T::Pausiert).to_string()
                    }
                    "status" => {
                        let server = Zugang::laden(&pfade.zugang).map(|z| z.server).unwrap_or_else(|| "–".into());
                        let zustand = tr(if pausiert || greifen_ausstehend { T::Pausiert } else { T::Aktiv });
                        i18n::f(i18n::aktuell(), T::StatusZeile, &[&zustand, &verbindung, &engine.anzahl(), &server])
                    }
                    _ => "unbekannter Befehl".to_string(),
                };
                let _ = antwort.send(text);
                continue;
            }
            Ereignis::Tray(aktion) => {
                use tippkraft::tray::TrayAktion;
                match aktion {
                    TrayAktion::Pause => {
                        // gleicher Weg wie `tippkraft pause`, danach Benachrichtigung
                        let (atx, arx) = mpsc::channel();
                        let _ = tx.send(Ereignis::Steuerung("pause".into(), atx));
                        std::thread::spawn(move || {
                            if let Ok(a) = arx.recv_timeout(Duration::from_secs(3)) {
                                benachrichtigen(&format!("tippkraft {a}"));
                            }
                        });
                    }
                    TrayAktion::Webtool => {
                        let url = Zugang::laden(&pfade.zugang).map(|z| z.server).unwrap_or_else(|| sync::STANDARD_SERVER.into());
                        let browser = std::env::var("TIPPKRAFT_BROWSER").unwrap_or_else(|_| "xdg-open".into());
                        let _ = std::process::Command::new(browser).arg(url).spawn();
                    }
                    TrayAktion::AppAusschliessen => {
                        if let Some(a) = &letzte_app {
                            let server = Zugang::laden(&pfade.zugang).map(|z| z.server).unwrap_or_else(|| sync::STANDARD_SERVER.into());
                            let browser = std::env::var("TIPPKRAFT_BROWSER").unwrap_or_else(|_| "xdg-open".into());
                            let _ = std::process::Command::new(browser).arg(tippkraft::tray::ausschliessen_url(&server, a)).spawn();
                        }
                    }
                    TrayAktion::Update => {
                        let browser = std::env::var("TIPPKRAFT_BROWSER").unwrap_or_else(|_| "xdg-open".into());
                        let _ = std::process::Command::new(browser).arg(RELEASES).spawn();
                    }
                    TrayAktion::Uebersicht => {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).arg("overview").spawn();
                        }
                    }
                    TrayAktion::Konto(i) => {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).args(["account", &(i + 1).to_string()]).spawn();
                        }
                    }
                    TrayAktion::Verbinden => {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).arg("connect").spawn();
                        }
                    }
                    TrayAktion::Vorbelegen => {
                        einstellungen.abfragen_vorbelegen = !einstellungen.abfragen_vorbelegen;
                        if let Err(e) = einstellungen.speichern(&einstellungen_pfad) {
                            protokoll!(Warnung, "settings_save_failed", error = Wert::fehler(&e));
                        }
                    }
                    TrayAktion::ProtokollSpeichern => {
                        // Status wie `tippkraft status` über denselben Weg holen, Datei im eigenen Thread schreiben
                        let (atx, arx) = mpsc::channel();
                        let _ = tx.send(Ereignis::Steuerung("status".into(), atx));
                        let konto = konto_info(&pfade);
                        std::thread::spawn(move || {
                            let status = arx.recv_timeout(Duration::from_secs(3)).unwrap_or_default();
                            protokoll_senden(&export_kopf(&status, &konto));
                        });
                    }
                    TrayAktion::Beenden => {
                        if let Some(w) = &mut weitergabe {
                            for k in weitergegeben.drain() {
                                let _ = w.emit(&[InputEvent::new(EventType::KEY.0, k.code(), 0)]);
                            }
                        }
                        protokoll!(Info, "quit", via = "tray");
                        protokoll::leeren();
                        std::process::exit(0);
                    }
                }
                continue;
            }
            Ereignis::PopupFertig { werte, loeschen, inhalt, html, gross, abbruch, auto } => {
                // F42: dieselben automatischen Werte wie in der Vorschau (Zufall, Zwischenablage), Variablen merken
                if let Some(w) = &werte {
                    engine.merken(tippkraft::format::auswerten(&inhalt, w, &auto).variablen);
                }
                let werte_vorhanden = werte.is_some();
                let werte_anzahl = werte.as_ref().map(|w| w.len());
                let (loeschen, aktionen) = match (werte, html) {
                    (Some(w), Some(h)) => (loeschen, tippkraft::engine::nach_popup_formatiert(&h, &inhalt, &w, &auto, gross)),
                    (Some(w), None) => (loeschen, nach_popup(&inhalt, &w, &auto, gross)),
                    // Abbruch: nichts löschen, nur den zurückgehaltenen Auslöser nachholen
                    (None, _) => (0, abbruch),
                };
                protokoll::popup_fertig(werte_anzahl, loeschen, &aktionen);
                if o.trocken {
                    println!("ersetzen loeschen={loeschen} {aktionen:?}");
                } else {
                    // Fokus muss erst ins ursprüngliche Fenster zurück: auf den Watcher warten statt fest zu schlafen
                    let start = std::time::Instant::now();
                    let wahl = fokus_abwarten(
                        fokus_beobachtet,
                        popup_ziel.as_deref(),
                        || aktuelle_app.lock().unwrap().clone(),
                        || start.elapsed(),
                        || herzschlag.store(jetzt_ms(), Ordering::Relaxed),
                        std::thread::sleep,
                    );
                    let ergebnis = match wahl {
                        Fokuswahl::TippenNachRuhe => "back",
                        Fokuswahl::TippenFallback => "fallback",
                        _ => "clipboard",
                    };
                    let app = aktuelle_app.lock().unwrap().clone();
                    protokoll!(Info, "focus_wait", result = ergebnis, waited_ms = start.elapsed().as_millis(), app = Wert::app(app.as_deref()));
                    if wahl == Fokuswahl::Ablage {
                        // nie ins falsche Fenster tippen: Text in die Zwischenablage, dem Nutzer Bescheid geben
                        let text: String = aktionen.iter().map(|a| match a { Aktion::Text(t) | Aktion::Html { text: t, .. } => t.as_str(), _ => "" }).collect();
                        // bei Abbruch (kein Text eingefügt) gibt es nichts zu melden; Meldung nur, wenn die Ablage wirklich gesetzt wurde
                        if werte_vorhanden && !text.is_empty() {
                            match ablage.setzen(&text, &|| herzschlag.store(jetzt_ms(), Ordering::Relaxed)) {
                                Ok(()) => benachrichtigen(&format!("tippkraft: {}", tr(T::FokusFehlt))),
                                Err(e) => {
                                    protokoll!(Fehler, "clipboard_failed", error = Wert::fehler(&e));
                                    benachrichtigen(&format!("tippkraft: {} ({e})", tr(T::FokusFehltAblage)))
                                }
                            }
                        }
                        continue;
                    }
                    std::thread::sleep(if wahl == Fokuswahl::TippenNachRuhe { FOKUS_RUHE } else { Duration::from_millis(200) });
                    if let Err(e) = ausgeben(wl.as_mut(), sitzung, &state, weitergabe.as_mut(), ablage.as_mut(), loeschen, &aktionen, o.verzoegerung, &|| herzschlag.store(jetzt_ms(), Ordering::Relaxed)) {
                        protokoll!(Fehler, "output_failed", after = "popup", error = Wert::fehler(&e));
                    }
                }
                continue;
            }
            Ereignis::Taste { key, wert } => (key, wert),
        };
        if test_haengen {
            std::thread::sleep(Duration::from_secs(30));
        }
        let kc = xkb::Keycode::new(key.code() as u32 + 8);
        // Während der Pause kommen die Tasten ohnehin beim Compositor an: nur mitzählen, nichts weitergeben
        if pausiert || greifen_ausstehend {
            match wert {
                0 => {
                    gedrueckt.remove(&key);
                    state.update_key(kc, xkb::KeyDirection::Up);
                }
                1 => {
                    gedrueckt.insert(key);
                    state.update_key(kc, xkb::KeyDirection::Down);
                }
                _ => {}
            }
            continue;
        }
        let mut weiter = |wert: i32| {
            if let Some(w) = &mut weitergabe {
                let _ = w.emit(&[InputEvent::new(EventType::KEY.0, key.code(), wert)]);
                match wert {
                    1 => weitergegeben.insert(key),
                    0 => weitergegeben.remove(&key),
                    _ => false,
                };
            }
        };

        match wert {
            0 => {
                gedrueckt.remove(&key);
                state.update_key(kc, xkb::KeyDirection::Up);
                if !zurueckgehalten.remove(&key) {
                    weiter(0);
                }
            }
            2 => {
                // gehaltene Taste: das Programm wiederholt nach eigenem Takt, Puffer ist dann unzuverlässig
                engine.eingabe(Eingabe::Zuruecksetzen);
                if !zurueckgehalten.contains(&key) {
                    weiter(2);
                }
            }
            _ => {
                gedrueckt.insert(key);
                if key == KeyCode::KEY_BACKSPACE && gedrueckt.contains(&KeyCode::KEY_LEFTCTRL) && gedrueckt.contains(&KeyCode::KEY_LEFTALT) {
                    protokoll!(Warnung, "quit", via = "emergency_stop");
                    protokoll::leeren();
                    std::process::exit(0);
                }
                let eingabe = klassifizieren(key, &state);
                state.update_key(kc, xkb::KeyDirection::Down);
                // Zeichen ohne Leertaste/Enter/Tab = Sofort-Kürzel: Taste geht durch, die Engine löscht das ganze Kürzel
                let sofort = matches!(eingabe, Some(Eingabe::Zeichen(_)));
                let entscheidung = eingabe.map_or(Entscheidung::Durchlassen, |e| engine.eingabe(e));
                if !matches!(entscheidung, Entscheidung::Durchlassen) {
                    let app = aktuelle_app.lock().unwrap().clone();
                    protokoll::entscheidung(&entscheidung, sofort, app.as_deref());
                }
                match entscheidung {
                    Entscheidung::Durchlassen => weiter(1),
                    Entscheidung::Popup { titel, loeschen, inhalt, html, gross, abbruch } => {
                        if sofort { durchtippen(&mut weiter, &mut zurueckgehalten, key) } else { zurueckgehalten.insert(key); }
                        let auto = engine.automatisch(&inhalt);
                        popup_ziel = aktuelle_app.lock().unwrap().clone();
                        popup_starten(tx.clone(), titel, loeschen, inhalt, html, gross, abbruch, auto, einstellungen.abfragen_vorbelegen);
                    }
                    Entscheidung::Ersetzen { loeschen, aktionen } => {
                        if sofort { durchtippen(&mut weiter, &mut zurueckgehalten, key) } else { zurueckgehalten.insert(key); }
                        if o.trocken {
                            println!("ersetzen loeschen={loeschen} {aktionen:?}");
                        } else {
                            // kurz warten, damit bereits weitergegebene Tasten vor der Ausgabe ankommen
                            std::thread::sleep(Duration::from_millis(15));
                            if let Err(e) = ausgeben(wl.as_mut(), sitzung, &state, weitergabe.as_mut(), ablage.as_mut(), loeschen, &aktionen, o.verzoegerung, &|| herzschlag.store(jetzt_ms(), Ordering::Relaxed)) {
                                protokoll!(Fehler, "output_failed", after = "shortcut", error = Wert::fehler(&e));
                            }
                        }
                    }
                }
            }
        }
    }
}

const FOKUS_RUHE: Duration = Duration::from_millis(60);
const FOKUS_SCHRITT: Duration = Duration::from_millis(20);
const FOKUS_GRENZE: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq)]
enum Fokuswahl {
    Warten,
    /// Fokus ist zurück: kurze Ruhezeit, dann tippen
    TippenNachRuhe,
    /// kein Watcher (--device, unbekannter Compositor) oder Zielfenster unbekannt: feste Wartezeit wie bisher
    TippenFallback,
    /// Fokus kam nicht zurück: nicht tippen, Text in die Zwischenablage
    Ablage,
}

fn fokus_wahl(beobachtet: bool, ziel: Option<&str>, jetzt: Option<&str>, vergangen: Duration) -> Fokuswahl {
    match (beobachtet, ziel) {
        (true, Some(z)) if jetzt == Some(z) => Fokuswahl::TippenNachRuhe,
        (true, Some(_)) if vergangen >= FOKUS_GRENZE => Fokuswahl::Ablage,
        (true, Some(_)) => Fokuswahl::Warten,
        _ => Fokuswahl::TippenFallback,
    }
}

/// Wartet, bis der Fokus ins Zielfenster zurück ist (#259). Uhr, Herzschlag und Schlafen kommen von außen,
/// damit der Test die Schleife ohne echte Zeit durchläuft (#274). Pro Schritt Herzschlag: Watchdog (2 s) darf nicht auslösen.
fn fokus_abwarten(beobachtet: bool, ziel: Option<&str>, jetzt: impl Fn() -> Option<String>, vergangen: impl Fn() -> Duration, herzschlag: impl Fn(), schlafen: impl Fn(Duration)) -> Fokuswahl {
    loop {
        let w = fokus_wahl(beobachtet, ziel, jetzt().as_deref(), vergangen());
        if w != Fokuswahl::Warten {
            return w;
        }
        herzschlag();
        schlafen(FOKUS_SCHRITT);
    }
}

/// Sofort-Kürzel: letzte Taste sofort ganz tippen (Druck + Loslassen) und die echte Freigabe später verschlucken.
/// Sonst wartet das Loslassen, bis `ausgeben` fertig ist, und der Kernel verwirft den erneuten Druck dieser Taste.
fn durchtippen(weiter: &mut impl FnMut(i32), zurueckgehalten: &mut HashSet<KeyCode>, key: KeyCode) {
    weiter(1);
    weiter(0);
    zurueckgehalten.insert(key);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_haelt_lastspitzen_aus() {
        // unter Last gemessen: über 2 s ohne Herzschlag, ohne dass die Schleife hing
        assert!(!haengt(4_000));
        assert!(haengt(WATCHDOG.as_millis() as u64 + 1));
    }

    #[test]
    fn fokus_warten_setzt_den_herzschlag_bis_zur_grenze() {
        // Fokus kommt nie zurück: die Schleife wartet bis FOKUS_GRENZE in simulierter Zeit
        use std::cell::{Cell, RefCell};
        let uhr = Cell::new(Duration::ZERO);
        let schlaege = RefCell::new(vec![Duration::ZERO]); // Herzschlag beim Start der Hauptschleife
        let wahl = fokus_abwarten(true, Some("mail"), || Some("popup".into()), || uhr.get(), || schlaege.borrow_mut().push(uhr.get()), |d| uhr.set(uhr.get() + d));
        assert_eq!(wahl, Fokuswahl::Ablage);
        let mut schlaege = schlaege.into_inner();
        schlaege.push(uhr.get()); // Ende des Wartens
        let groesste_luecke = schlaege.windows(2).map(|w| w[1] - w[0]).max().unwrap();
        assert!(groesste_luecke < WATCHDOG, "Watchdog löst aus: {groesste_luecke:?} ohne Herzschlag");
    }

    #[test]
    fn fokus_warten_endet_sobald_der_fokus_zurueck_ist() {
        use std::cell::Cell;
        let uhr = Cell::new(Duration::ZERO);
        let wahl = fokus_abwarten(true, Some("mail"), || Some(if uhr.get() >= Duration::from_millis(100) { "mail" } else { "popup" }.into()), || uhr.get(), || {}, |d| uhr.set(uhr.get() + d));
        assert_eq!((wahl, uhr.get()), (Fokuswahl::TippenNachRuhe, Duration::from_millis(100)));
    }

    #[test]
    fn fokus_wahl_entscheidet_ueber_tippen() {
        let s = Duration::from_millis;
        assert_eq!(fokus_wahl(true, Some("mail"), Some("mail"), s(10)), Fokuswahl::TippenNachRuhe, "Fokus zurück");
        assert_eq!(fokus_wahl(true, Some("mail"), Some("popup"), s(500)), Fokuswahl::Warten, "noch im Popup");
        assert_eq!(fokus_wahl(true, Some("mail"), None, s(1999)), Fokuswahl::Warten);
        assert_eq!(fokus_wahl(true, Some("mail"), Some("popup"), s(2000)), Fokuswahl::Ablage, "Zeitüberschreitung");
        assert_eq!(fokus_wahl(false, None, None, s(0)), Fokuswahl::TippenFallback, "kein Watcher");
        assert_eq!(fokus_wahl(true, None, Some("x"), s(0)), Fokuswahl::TippenFallback, "Ziel unbekannt");
    }

    #[test]
    fn sofort_taste_wird_sofort_losgelassen_und_freigabe_verschluckt() {
        let (mut ereignisse, mut zurueck) = (vec![], HashSet::new());
        durchtippen(&mut |w| ereignisse.push(w), &mut zurueck, KeyCode::KEY_Y);
        assert_eq!(ereignisse, [1, 0]);
        assert!(zurueck.contains(&KeyCode::KEY_Y));
    }

    #[test]
    fn paketinstallation_bleibt_in_usr() {
        use std::path::Path;
        assert!(systemweit(Path::new("/usr/bin/tippkraft")));
        assert!(!systemweit(Path::new("/home/a/.local/bin/tippkraft")));
        assert!(unit(Path::new("/usr/bin/tippkraft")).contains("ExecStart=/usr/bin/tippkraft run\n"));
        assert!(unit(Path::new("/home/a/.local/bin/tippkraft")).contains("ExecStart=%h/.local/bin/tippkraft run\n"));
    }

    fn keys(ks: &[KeyCode]) -> AttributeSet<KeyCode> {
        let mut a = AttributeSet::new();
        for k in ks {
            a.insert(*k);
        }
        a
    }

    #[test]
    fn maeuse_mit_tasten_werden_nicht_uebernommen() {
        let tastatur = keys(&[KeyCode::KEY_A, KeyCode::KEY_Z, KeyCode::KEY_ENTER]);
        assert!(tastatur_ohne_achsen(Some("Keychron K2"), Some(&tastatur), false));
        // MX Master 3 und Keychron-Zweitschnittstelle: Tasten A–Z plus Maus-/Absolutachsen
        assert!(!tastatur_ohne_achsen(Some("Logitech MX Master 3 for Mac"), Some(&tastatur), true));
        assert!(!tastatur_ohne_achsen(Some(WEITERGABE_NAME), Some(&tastatur), false));
        assert!(!tastatur_ohne_achsen(Some("Power Button"), Some(&keys(&[KeyCode::KEY_POWER])), false));
    }
}
