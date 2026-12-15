//! Tray-Icon (F13): StatusNotifierItem über ksni, Icon wird zur Laufzeit gezeichnet.

use crate::i18n::{Sprache, T, f, text};
use crate::sync::Verbindung;

#[derive(Debug, Clone, PartialEq)]
pub struct TrayZustand {
    pub pausiert: bool,
    pub verbindung: Verbindung,
    pub anzahl: usize,
    pub server: String,
    pub sprache: Sprache,
    /// Neuere Version, falls verfügbar (F21)
    pub update: Option<String>,
    /// #196: (Anzeigename, aktiv) je gespeichertem Konto
    pub konten: Vec<(String, bool)>,
    /// #263: Häkchen „Abfragen vorbelegen“
    pub vorbelegen: bool,
    /// Kennung des zuletzt fokussierten fremden Fensters, für „App ausschließen“
    pub letzte_app: Option<String>,
}

/// Leisten und Eigenfenster werden beim Klick ins Tray fokussiert und dürfen die zuletzt benutzte App nicht verdrängen.
const NICHT_FREMD: [&str; 6] = [crate::engine::POPUP_APP_ID, crate::engine::UEBERSICHT_APP_ID, "plasmashell", "org.kde.plasmashell", "xfce4-panel", "gnome-shell"];

pub fn fremde_app(app: &str) -> bool {
    !NICHT_FREMD.iter().any(|n| n.eq_ignore_ascii_case(app))
}

/// Seite der Ausschlussliste im Webtool, Kennung vorausgefüllt
pub fn ausschliessen_url(server: &str, app: &str) -> String {
    let kodiert: String = app.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("{}/app/settings/devices?app={kodiert}#ausschluss", server.trim_end_matches('/'))
}

fn gekuerzt(id: &str) -> String {
    if id.chars().count() > 40 { id.chars().take(40).chain(['…']).collect() } else { id.into() }
}

fn verbindung_kurz(s: Sprache, v: Verbindung) -> &'static str {
    text(
        s,
        match v {
            Verbindung::Verbunden => T::KurzVerbunden,
            Verbindung::Offline => T::KurzOffline,
            Verbindung::TokenUngueltig => T::KurzTokenUngueltig,
            Verbindung::NichtAngemeldet => T::KurzNichtVerbunden,
            Verbindung::ServerNeuer => T::KurzServerNeuer,
            Verbindung::TarifGrenze => T::KurzTarifGrenze,
        },
    )
}

pub fn statuszeile(z: &TrayZustand) -> String {
    let s = z.sprache;
    format!("{} · {} · {}", text(s, if z.pausiert { T::TrayPausiert } else { T::TrayAktiv }), verbindung_kurz(s, z.verbindung), f(s, T::TrayBausteine, &[&z.anzahl]))
}

fn warnung(z: &TrayZustand) -> bool {
    matches!(z.verbindung, Verbindung::Offline | Verbindung::TokenUngueltig | Verbindung::ServerNeuer | Verbindung::TarifGrenze)
}

// Logo (docs/brand/logo.svg, viewBox 32): Rahmen mit runden Ecken, Dreieck als gedrückte Taste
fn im_rund_rechteck(x: f32, y: f32, a: f32, b: f32, r: f32) -> bool {
    if x < a || y < a || x > b || y > b {
        return false;
    }
    let dx = (a + r - x).max(x - (b - r)).max(0.0);
    let dy = (a + r - y).max(y - (b - r)).max(0.0);
    dx * dx + dy * dy <= r * r
}

fn im_dreieck(x: f32, y: f32) -> bool {
    // (10,12), (22,12), (16,21)
    let kante = |ax: f32, ay: f32, bx: f32, by: f32| (bx - ax) * (y - ay) - (by - ay) * (x - ax);
    let (d1, d2, d3) = (kante(10.0, 12.0, 22.0, 12.0), kante(22.0, 12.0, 16.0, 21.0), kante(16.0, 21.0, 10.0, 12.0));
    (d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0) || (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0)
}

/// Icon als ARGB32, mit 4×4-Supersampling für glatte Kanten
pub fn icon(groesse: i32, z: &TrayZustand) -> ksni::Icon {
    let logo: [u8; 3] = if z.pausiert { [0x8a, 0x8a, 0x8a] } else { [0xd9, 0x48, 0x0f] };
    let punkt = warnung(z);
    let skala = 32.0 / groesse as f32;
    let mut data = Vec::with_capacity((groesse * groesse * 4) as usize);
    for py in 0..groesse {
        for px in 0..groesse {
            let (mut deckung, mut r, mut g, mut b) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 4.0) * skala;
                    let y = (py as f32 + (sy as f32 + 0.5) / 4.0) * skala;
                    let abstand = ((x - 26.0).powi(2) + (y - 26.0).powi(2)).sqrt();
                    let farbe = if punkt && abstand <= 3.5 {
                        Some([0xf5, 0xb3, 0x01])
                    } else if punkt && abstand <= 5.0 {
                        Some([0x1a, 0x1a, 0x1a]) // dunkler Rand, damit der Punkt auf dem Logo sichtbar ist
                    } else if (im_rund_rechteck(x, y, 3.0, 29.0, 6.0) && !im_rund_rechteck(x, y, 6.5, 25.5, 3.5)) || im_dreieck(x, y) {
                        Some(logo)
                    } else {
                        None
                    };
                    if let Some(c) = farbe {
                        deckung += 1.0;
                        r += c[0] as f32;
                        g += c[1] as f32;
                        b += c[2] as f32;
                    }
                }
            }
            if deckung == 0.0 {
                data.extend([0, 0, 0, 0]);
            } else {
                data.extend([(deckung / 16.0 * 255.0).round() as u8, (r / deckung).round() as u8, (g / deckung).round() as u8, (b / deckung).round() as u8]);
            }
        }
    }
    ksni::Icon { width: groesse, height: groesse, data }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAktion {
    Pause,
    Uebersicht,
    Webtool,
    Verbinden,
    Update,
    Beenden,
    /// #196: zu Konto Nr. i wechseln
    Konto(usize),
    /// #260: Protokoll in den Download-Ordner, Ordner und Mailentwurf öffnen
    ProtokollSpeichern,
    /// #263: Vorbelegen der Abfragen an/aus
    Vorbelegen,
    AppAusschliessen,
}

pub struct Tray {
    pub zustand: TrayZustand,
    pub senden: Box<dyn Fn(TrayAktion) + Send>,
}

impl Tray {
    /// #196: Untermenü nur, wenn mehr als ein Konto gespeichert ist
    fn konto_menue(&self) -> Option<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, SubMenu};
        if self.zustand.konten.len() < 2 {
            return None;
        }
        let submenu = self
            .zustand
            .konten
            .iter()
            .enumerate()
            .map(|(i, (name, aktiv))| {
                CheckmarkItem {
                    label: name.clone(),
                    checked: *aktiv,
                    enabled: !aktiv,
                    activate: Box::new(move |t: &mut Self| (t.senden)(TrayAktion::Konto(i))),
                    ..Default::default()
                }
                .into()
            })
            .collect();
        Some(SubMenu { label: text(self.zustand.sprache, T::TrayKonto).into(), submenu, ..Default::default() }.into())
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "tippkraft".into()
    }
    fn title(&self) -> String {
        "tippkraft".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![icon(32, &self.zustand), icon(64, &self.zustand)]
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "tippkraft".into(), description: statuszeile(&self.zustand), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        (self.senden)(TrayAktion::Pause);
    }
    /// Mittelklick öffnet die Übersicht (F15 Q6)
    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        (self.senden)(TrayAktion::Uebersicht);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let eintrag = |label: &str, aktion: TrayAktion| -> ksni::MenuItem<Self> {
            StandardItem { label: label.into(), activate: Box::new(move |t: &mut Self| (t.senden)(aktion)), ..Default::default() }.into()
        };
        let s = self.zustand.sprache;
        let mut kopf: Vec<ksni::MenuItem<Self>> = vec![StandardItem { label: statuszeile(&self.zustand), enabled: false, ..Default::default() }.into()];
        if let Some(v) = &self.zustand.update {
            kopf.push(eintrag(&crate::i18n::f(s, T::TrayUpdate, &[v]), TrayAktion::Update));
        }
        kopf.into_iter().chain(vec![
            ksni::MenuItem::Separator,
            eintrag(text(s, if self.zustand.pausiert { T::TrayFortsetzen } else { T::TrayPausieren }), TrayAktion::Pause),
            eintrag(text(s, T::TrayUebersicht), TrayAktion::Uebersicht),
            eintrag(text(s, T::TrayWebtool), TrayAktion::Webtool),
            match &self.zustand.letzte_app {
                Some(id) => eintrag(&f(s, T::TrayAusschliessen, &[&gekuerzt(id)]), TrayAktion::AppAusschliessen),
                None => StandardItem { label: text(s, T::TrayAusschliessenAus).into(), enabled: false, ..Default::default() }.into(),
            },
            eintrag(text(s, T::TrayNeuVerbinden), TrayAktion::Verbinden),
        ])
        .chain(self.konto_menue())
        .chain(vec![
            ksni::menu::CheckmarkItem {
                label: text(s, T::TrayVorbelegen).into(),
                checked: self.zustand.vorbelegen,
                activate: Box::new(|t: &mut Self| (t.senden)(TrayAktion::Vorbelegen)),
                ..Default::default()
            }
            .into(),
            eintrag(text(s, T::TrayProtokoll), TrayAktion::ProtokollSpeichern),
            ksni::MenuItem::Separator,
            eintrag(text(s, T::TrayBeenden), TrayAktion::Beenden),
        ])
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(pausiert: bool, verbindung: Verbindung) -> TrayZustand {
        TrayZustand { pausiert, verbindung, anzahl: 3, server: "http://localhost:4321".into(), sprache: Sprache::De, update: None, konten: Vec::new(), vorbelegen: true, letzte_app: None }
    }

    /// ARGB eines Pixels
    fn px(i: &ksni::Icon, x: i32, y: i32) -> [u8; 4] {
        let o = ((y * i.width + x) * 4) as usize;
        [i.data[o], i.data[o + 1], i.data[o + 2], i.data[o + 3]]
    }

    #[test]
    fn statuszeile_ac3() {
        assert_eq!(statuszeile(&z(false, Verbindung::Verbunden)), "Aktiv · verbunden · 3 Bausteine");
        assert_eq!(statuszeile(&z(true, Verbindung::Offline)), "Pausiert · offline · 3 Bausteine");
        assert_eq!(statuszeile(&z(false, Verbindung::NichtAngemeldet)), "Aktiv · nicht verbunden · 3 Bausteine");
        let en = TrayZustand { sprache: Sprache::En, ..z(true, Verbindung::TokenUngueltig) };
        assert_eq!(statuszeile(&en), "Paused · token invalid · 3 snippets");
    }

    #[test]
    fn icon_farbe_und_warnpunkt_ac2() {
        let aktiv = icon(32, &z(false, Verbindung::Verbunden));
        assert_eq!((aktiv.width, aktiv.height, aktiv.data.len()), (32, 32, 32 * 32 * 4));
        assert_eq!(px(&aktiv, 0, 0)[0], 0, "Ecke transparent");
        assert_eq!(px(&aktiv, 4, 16), [255, 0xd9, 0x48, 0x0f], "Rahmen in Akzentfarbe");
        assert_eq!(px(&aktiv, 16, 9)[0], 0, "Innenraum über dem Dreieck transparent");
        assert_eq!(px(&aktiv, 16, 15), [255, 0xd9, 0x48, 0x0f], "Dreieck");
        assert_eq!(px(&aktiv, 26, 26)[1..], [0xd9, 0x48, 0x0f], "ohne Warnung kein Punkt");

        let pause = icon(32, &z(true, Verbindung::Verbunden));
        assert_eq!(px(&pause, 4, 16), [255, 0x8a, 0x8a, 0x8a], "pausiert grau");

        let offline = icon(64, &z(false, Verbindung::Offline));
        assert_eq!(px(&offline, 52, 52), [255, 0xf5, 0xb3, 0x01], "gelber Warnpunkt");
    }

    #[test]
    fn haekchen_abfragen_vorbelegen_263() {
        use ksni::Tray as _;
        let gesendet = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let g = gesendet.clone();
        for (vorbelegen, sprache, label) in [(true, Sprache::De, "Abfragen vorbelegen"), (false, Sprache::En, "Prefill prompts")] {
            let g = g.clone();
            let mut t = Tray { zustand: TrayZustand { vorbelegen, sprache, ..z(false, Verbindung::Verbunden) }, senden: Box::new(move |a| g.lock().unwrap().push(a)) };
            let mut menue = t.menu();
            let Some(ksni::MenuItem::Checkmark(h)) = menue.iter_mut().find(|m| matches!(m, ksni::MenuItem::Checkmark(c) if c.label == label)) else { panic!("kein Häkchen {label}") };
            assert_eq!(h.checked, vorbelegen);
            let activate = std::mem::replace(&mut h.activate, Box::new(|_| {}));
            activate(&mut t);
        }
        assert_eq!(*gesendet.lock().unwrap(), [TrayAktion::Vorbelegen, TrayAktion::Vorbelegen]);
    }

    #[test]
    fn protokoll_eintrag_ueber_beenden_260_ac5() {
        use ksni::Tray as _;
        let t = Tray { zustand: z(false, Verbindung::Verbunden), senden: Box::new(|_| {}) };
        let labels: Vec<String> = t.menu().iter().map(|m| match m { ksni::MenuItem::Standard(s) => s.label.clone(), ksni::MenuItem::Separator => "---".into(), _ => "?".into() }).collect();
        assert_eq!(labels[labels.len() - 3..], ["Protokoll für den Support speichern…", "---", "Beenden"]);
    }

    fn labels(t: &Tray) -> Vec<(String, bool)> {
        use ksni::Tray as _;
        t.menu().iter().filter_map(|m| match m { ksni::MenuItem::Standard(s) => Some((s.label.clone(), s.enabled)), _ => None }).collect()
    }

    #[test]
    fn app_ausschliessen_menue() {
        let mit = |app: Option<&str>, sprache| Tray { zustand: TrayZustand { letzte_app: app.map(Into::into), sprache, ..z(false, Verbindung::Verbunden) }, senden: Box::new(|_| {}) };
        let l = labels(&mit(Some("org.keepassxc.KeePassXC"), Sprache::De));
        let i = l.iter().position(|(x, _)| x == "Webtool öffnen").unwrap();
        assert_eq!(l[i + 1], ("App ausschließen: org.keepassxc.KeePassXC…".into(), true));
        assert_eq!(labels(&mit(Some("x"), Sprache::En))[i + 1].0, "Exclude app: x…");
        let lang = "a".repeat(41);
        assert_eq!(labels(&mit(Some(&lang), Sprache::De))[i + 1].0, format!("App ausschließen: {}……", "a".repeat(40)));
        assert_eq!(labels(&mit(None, Sprache::De))[i + 1], ("App ausschließen (erst in die App klicken)".into(), false));
        assert_eq!(labels(&mit(None, Sprache::En))[i + 1].0, "Exclude app (click into the app first)");
    }

    #[test]
    fn app_ausschliessen_url_kodiert() {
        assert_eq!(ausschliessen_url("https://tippkraft.com/", "com.onepassword.OnePassword"), "https://tippkraft.com/app/settings/devices?app=com.onepassword.OnePassword#ausschluss");
        assert_eq!(ausschliessen_url("http://x", "a b&c#ä"), "http://x/app/settings/devices?app=a%20b%26c%23%C3%A4#ausschluss");
    }

    #[test]
    fn eigene_fenster_und_leisten_sind_nicht_fremd() {
        for n in ["tippkraft-popup", "TIPPKRAFT-UEBERSICHT", "plasmashell", "org.kde.plasmashell", "xfce4-panel", "gnome-shell"] {
            assert!(!fremde_app(n), "{n}");
        }
        assert!(fremde_app("org.keepassxc.KeePassXC"));
    }
}
