//! Tela do sistema no estilo XDJ: waveforms empilhadas, informações dos decks e biblioteca.
//! Pensada para 1366x768 e operada pela controladora; o teclado serve para testes.

mod principal;
pub mod skin;

use crate::app::{Loader, SharedApp};
use crate::engine::fx::step_beats;
use crate::library::Focus;
use crate::search;
use crate::shared::{Cmd, CmdTx, DeckSnap, SharedSnap, Snapshot};
use crate::track::Track;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Painter, Rect, Stroke};
use std::sync::Arc;
use std::time::Duration;

const BG: Color32 = Color32::from_rgb(9, 11, 14);
const PANEL: Color32 = Color32::from_rgb(20, 23, 28);
const PANEL2: Color32 = Color32::from_rgb(28, 32, 39);
const LINE: Color32 = Color32::from_rgb(44, 50, 60);
const TEXT: Color32 = Color32::from_rgb(232, 235, 240);
const DIM: Color32 = Color32::from_rgb(130, 140, 155);
const ACCENT: Color32 = Color32::from_rgb(198, 240, 0);
const RED: Color32 = Color32::from_rgb(255, 70, 70);
const ORANGE: Color32 = Color32::from_rgb(255, 150, 40);
/// Modo leve (placa de vídeo antiga): menos desenho por quadro e 30 quadros por segundo.
static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn light() -> bool {
    LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Placas fracas ou sem aceleração: liga o modo leve sozinho (no "automático").
pub fn weak_gpu(renderer: &str) -> bool {
    let r = renderer.to_lowercase();
    ["hd graphics 2000", "hd graphics 3000", "sandybridge", "snb gt", "ironlake", "llvmpipe", "softpipe", "software"]
        .iter()
        .any(|k| r.contains(k))
}

/// Paleta da waveform escolhida nas configurações (graves, médios, agudos).
pub(crate) static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Zoom da waveform: segundos visíveis (5 níveis, como na XDJ). Tocar na waveform troca.
pub const ZOOMS: [f64; 5] = [2.0, 4.0, 6.0, 10.0, 16.0];

struct Overview {
    gen: u64,
    width: usize,
    cols: Vec<[u8; 3]>,
}

pub struct DjOsApp {
    app: SharedApp,
    cmd: CmdTx,
    snap: SharedSnap,
    loader: Loader,
    trash: rtrb::Consumer<Arc<Track>>,
    overview: [Option<Overview>; 4],
    xf: f32,
    frame: u64,
    /// Contagem ao vivo da pesquisa: (texto, quantas músicas).
    search_count: (String, usize),
    last_frame: std::time::Instant,
    /// Estado dos decks guardado por último (para retomar depois de um travamento).
    resume_saved: String,
    resume_at: std::time::Instant,
    /// Último quadro contado no histórico (tempo no ar de cada música).
    history_at: std::time::Instant,
    /// Até quando mostrar "LIM" (o limitador do master trabalhou há pouco).
    lim_until: std::time::Instant,
    /// Roda do mouse nas configurações: pixels acumulados até virar um passo.
    wheel: std::cell::Cell<f32>,
    /// Memória por música: último estado de cue/hotcues/loop visto em cada deck.
    persist: [Persist; 4],
}

/// Cue, hotcues e loop de um deck, para saber quando mudaram e precisam ser salvos.
type CueState = (f64, [Option<f64>; 8], Option<(f64, f64, f64)>);

#[derive(Default)]
struct Persist {
    gen: u64,
    state: Option<CueState>,
    changed_at: Option<std::time::Instant>,
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0);
    format!("{:02}:{:02}.{}", (s / 60.0) as u32, (s % 60.0) as u32, ((s * 10.0) % 10.0) as u32)
}

/// Aumento das letras (CONFIG → TELA → Tamanho da letra), em milésimos. Só as letras crescem:
/// os quadros e botões ficam do mesmo tamanho (a tela inteira ampliada ficava grande demais).
/// Rolagem da lista da configuração: (primeira linha, seleção do último quadro, aba, sobra do
/// arrasto com o dedo).
static CONFIG_ROLAGEM: parking_lot::Mutex<(usize, Option<usize>, usize, f32)> = parking_lot::Mutex::new((0, None, 0, 0.0));

pub(crate) static LETRA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1000);

/// Tamanho de letra já com o aumento escolhido. Só a letra pequena cresce, até 20: a grande (nome
/// do efeito, BPM, número do deck) já se lê e não cabe maior nos quadros.
pub(crate) fn letra(size: f32) -> f32 {
    let f = LETRA.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
    (size * f).min(size.max(20.0))
}

fn text(p: &Painter, pos: egui::Pos2, align: Align2, s: impl ToString, size: f32, color: Color32) -> Rect {
    p.text(pos, align, s, FontId::proportional(letra(size)), color)
}

fn mono(p: &Painter, pos: egui::Pos2, align: Align2, s: impl ToString, size: f32, color: Color32) -> Rect {
    p.text(pos, align, s, FontId::monospace(letra(size)), color)
}

/// Etiqueta do tom (Camelot, ex.: "8A") na cor da roda, encostada à direita em `right_center`.
fn key_badge(p: &Painter, right_center: egui::Pos2, key: u8, size: f32) -> Rect {
    let [r, g, b] = crate::key::color(key);
    let col = Color32::from_rgb(r, g, b);
    let w = size * 2.6;
    let rect = Rect::from_min_size(pos2(right_center.x - w, right_center.y - size * 0.75), vec2(w, size * 1.5));
    p.rect_filled(rect, 4.0, col.gamma_multiply(0.22));
    p.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, col));
    mono(p, rect.center(), Align2::CENTER_CENTER, crate::key::label(key), size, col);
    rect
}

impl DjOsApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        app: SharedApp,
        cmd: CmdTx,
        snap: SharedSnap,
        loader: Loader,
        trash: rtrb::Consumer<Arc<Track>>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        principal::install_fonts(&cc.egui_ctx);
        if let Some(gl) = cc.gl.as_ref() {
            use eframe::glow::HasContext;
            let renderer = unsafe { gl.get_parameter_string(eframe::glow::RENDERER) };
            eprintln!("[djos] placa de vídeo: {renderer}{}", if weak_gpu(&renderer) { " (modo leve automático)" } else { "" });
            app.lock().gpu = renderer;
        }
        Self { app, cmd, snap, loader, trash, overview: Default::default(), xf: 0.5, frame: 0, search_count: (String::new(), 0), last_frame: std::time::Instant::now(), lim_until: std::time::Instant::now(), history_at: std::time::Instant::now(), resume_saved: String::new(), resume_at: std::time::Instant::now(), wheel: Default::default(), persist: Default::default() }
    }

    /// Atalhos para testar sem a controladora.
    fn keyboard(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        // Ctrl+R: grava / para de gravar o set.
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::R)) {
            crate::record::toggle(&self.app, &self.cmd, snap.sample_rate);
        }
        let (side_l, side_r) = {
            let a = self.app.lock();
            (a.side[0], a.side[1])
        };
        // Pesquisa aberta: o teclado do computador digita direto e as setas andam pelas teclas.
        {
            let mut a = self.app.lock();
            if a.search.is_some() {
                let pass = a.search.as_ref().is_some_and(|u| u.purpose != search::Purpose::Search);
                ctx.input(|i| {
                    for e in &i.events {
                        if let egui::Event::Text(t) = e {
                            for c in t.chars().filter(|c| c.is_alphanumeric() || *c == ' ') {
                                let k = if c == ' ' {
                                    "ESPAÇO".to_string()
                                } else if pass {
                                    c.to_string()
                                } else {
                                    c.to_uppercase().to_string()
                                };
                                if let Some(ui) = a.search.as_mut() {
                                    if ui.query.chars().count() < 40 {
                                        if k == "ESPAÇO" {
                                            search::press_key(&mut a, "ESPAÇO");
                                        } else {
                                            ui.query.push_str(&k);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let moves = [(Key::ArrowUp, -1, 0), (Key::ArrowDown, 1, 0), (Key::ArrowLeft, 0, -1), (Key::ArrowRight, 0, 1)];
                    for (k, dr, dc) in moves {
                        if i.key_pressed(k) {
                            if let Some(ui) = a.search.as_mut() {
                                ui.move_by(dr, dc);
                            }
                        }
                    }
                    if i.key_pressed(Key::Backspace) {
                        search::press_key(&mut a, "APAGAR");
                    }
                    if i.key_pressed(Key::Enter) {
                        search::submit(&mut a);
                    }
                    if i.key_pressed(Key::Escape) {
                        search::close(&mut a);
                    }
                });
                return;
            }
        }
        // F10 abre/fecha as configurações; com elas abertas, ↑↓ andam, ← abas, → itens, Enter
        // aciona, Esc fecha.
        if ctx.input(|i| i.key_pressed(Key::F10)) {
            crate::settings::toggle(&mut self.app.lock());
        }
        if self.app.lock().settings_ui.is_some() {
            let (up, down, enter, esc, left, right) = ctx.input(|i| {
                (
                    i.key_pressed(Key::ArrowUp),
                    i.key_pressed(Key::ArrowDown),
                    i.key_pressed(Key::Enter),
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::ArrowLeft),
                    i.key_pressed(Key::ArrowRight),
                )
            });
            let mut a = self.app.lock();
            if left || right {
                crate::settings::focus_tabs(&mut a, left);
            }
            if up {
                crate::settings::scroll(&mut a, -1);
            }
            if down {
                crate::settings::scroll(&mut a, 1);
            }
            if esc {
                crate::settings::close(&mut a);
            }
            drop(a);
            if enter {
                crate::settings::activate(&self.app, &self.cmd);
            }
            return;
        }
        ctx.input(|i| {
            let mut a = self.app.lock();
            // Delete: na fila só tira a música dela (nunca apaga o arquivo); fora dela, apaga a
            // música interna ou a gravação (com confirmação).
            if i.key_pressed(Key::Delete) {
                if a.lib.focus == crate::library::Focus::Prepare {
                    let msg = crate::midi::mapa::fila_shift_load(&mut a);
                    a.toast(msg);
                } else {
                    a.delete_selected();
                }
            }
            if i.modifiers.ctrl && i.key_pressed(Key::S) {
                if let Some(path) = a.lib.selected_path() {
                    drop(a);
                    let msg = crate::import::start(&self.app, path);
                    self.app.lock().toast(msg);
                    return;
                }
            }
            // F troca o filtro da lista; Ctrl+P salva a fila como playlist.
            if !i.modifiers.ctrl && i.key_pressed(Key::F) {
                let f = a.lib.proximo_filtro();
                a.toast(format!("Filtro: {f}"));
            }
            if i.modifiers.ctrl && i.key_pressed(Key::P) {
                crate::midi::mapa::salvar_fila(&mut a);
            }
            if i.modifiers.ctrl && i.key_pressed(Key::A) {
                let msg = crate::automix::alternar(&mut a, &self.cmd);
                a.toast(msg);
            }
            if i.modifiers.ctrl && i.key_pressed(Key::F) {
                search::open(&mut a);
                return;
            }
            if i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp) {
                // Mexer na lista abre o browser em tela cheia (como girar o BROWSE).
                a.big_browser = true;
                a.lib.scroll(if i.key_pressed(Key::ArrowDown) { 1 } else { -1 });
            }
            if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                a.wave_zoom = a.wave_zoom.saturating_sub(1);
            }
            if i.key_pressed(Key::Minus) {
                a.wave_zoom = (a.wave_zoom + 1).min(ZOOMS.len() - 1);
            }
            if i.key_pressed(Key::PageDown) {
                a.lib.scroll(12);
            }
            if i.key_pressed(Key::PageUp) {
                a.lib.scroll(-12);
            }
            if i.key_pressed(Key::Tab) {
                a.lib.toggle_focus();
            }
            if i.key_pressed(Key::Enter) && a.lib.focus == Focus::Folders {
                a.lib.open_selected();
            }
            if i.key_pressed(Key::B) {
                a.big_browser = !a.big_browser;
            }
            for (k, d) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2), (Key::Num4, 3)] {
                if i.key_pressed(k) {
                    if let Some(t) = a.lib.selected_track() {
                        self.loader.load_deck(&mut a, d, t.path);
                        a.big_browser = false;
                    }
                }
            }
        });
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        let released = |k: Key| ctx.input(|i| i.key_released(k));
        for (d, k) in [(side_l, Key::Q), (side_r, Key::P)] {
            if pressed(k) {
                self.cmd.send(Cmd::Keylock { deck: d, on: !snap.decks[d].keylock });
            }
        }
        // REVERSE (C / J) e freio (V / H); Ctrl+U liga/desliga o QUANTIZE.
        for (d, rev, brake) in [(side_l, Key::C, Key::V), (side_r, Key::J, Key::H)] {
            if pressed(rev) {
                self.cmd.send(Cmd::Reverse { deck: d, on: !snap.decks[d].reverse });
            }
            if pressed(brake) {
                self.cmd.send(Cmd::Brake(d));
            }
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::U)) {
            crate::midi::mapa::alternar_quantize(&self.app, &self.cmd);
        }
        for (d, play, cue, sync) in [(side_l, Key::Z, Key::X, Key::S), (side_r, Key::M, Key::N, Key::K)] {
            if pressed(play) {
                self.cmd.send(Cmd::PlayToggle(d));
            }
            if pressed(cue) {
                self.cmd.send(Cmd::Cue { deck: d, down: true });
            }
            if released(cue) {
                self.cmd.send(Cmd::Cue { deck: d, down: false });
            }
            if pressed(sync) {
                self.cmd.send(Cmd::Sync(d));
            }
        }
        // Efeitos: F1/F5 alavanca, F2/F6 batida menor, F3/F7 batida maior, F4/F8 troca o efeito.
        for (side, d, [lever, less, more, pick]) in
            [(0, side_l, [Key::F1, Key::F2, Key::F3, Key::F4]), (1, side_r, [Key::F5, Key::F6, Key::F7, Key::F8])]
        {
            let f = snap.decks[d].fx[0];
            if pressed(lever) {
                if f.level < 0.01 {
                    self.cmd.send(Cmd::FxLevel { deck: d, slot: 0, v: 0.6 });
                }
                self.cmd.send(Cmd::FxActive { deck: d, slot: 0, on: !f.active });
            }
            for (k, dir) in [(less, -1), (more, 1)] {
                if pressed(k) {
                    self.cmd.send(Cmd::FxBeats { deck: d, slot: 0, beats: step_beats(f.beats, dir) });
                }
            }
            if pressed(pick) {
                let mut a = self.app.lock();
                let shown = a.fx_pick[side].map_or(f.kind, |(k, _)| k);
                a.fx_pick[side] = Some((shown.next(1), std::time::Instant::now()));
            }
        }
        let dx = ctx.input(|i| {
            (if i.key_down(Key::ArrowRight) { 1.0 } else { 0.0 }) - (if i.key_down(Key::ArrowLeft) { 1.0 } else { 0.0 })
        });
        if dx != 0.0 {
            self.xf = (self.xf + dx * 0.02).clamp(0.0, 1.0);
            self.cmd.send(Cmd::Crossfader(self.xf));
        }
    }

    /// Diagnóstico: DJOS_DEMO carrega as duas primeiras músicas de ~/DJOS/musicas e toca;
    /// DJOS_SCREENSHOT=<arquivo> salva a tela (RGBA cru com cabeçalho "largura altura\n").
    fn diagnostics(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        if std::env::var_os("DJOS_DEMO").is_some() {
            let dir = crate::app::data_dir().join("musicas");
            if self.frame == 5 {
                let mut files: Vec<_> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
                files.sort();
                let mut a = self.app.lock();
                for (d, f) in files.into_iter().take(2).enumerate() {
                    self.loader.load_deck(&mut a, d, f);
                }
            }
            if self.frame == 60 {
                self.cmd.send(Cmd::Hotcue { deck: 0, idx: 0, down: true });
                self.cmd.send(Cmd::Hotcue { deck: 0, idx: 0, down: false });
                self.cmd.send(Cmd::PlayToggle(0));
                self.cmd.send(Cmd::PlayToggle(1));
                self.cmd.send(Cmd::Sync(1));
                self.cmd.send(Cmd::FxLevel { deck: 0, slot: 0, v: 0.6 });
                self.cmd.send(Cmd::FxActive { deck: 0, slot: 0, on: true });
                self.cmd.send(Cmd::LoopAuto { deck: 1, beats: 4.0 });
            }
        }
        if let (Ok(q), 30) = (std::env::var("DJOS_DEMO_BUSCA"), self.frame) {
            let mut a = self.app.lock();
            search::open(&mut a);
            if let Some(u) = a.search.as_mut() {
                u.query = q.to_uppercase();
                u.go_to("ENTER");
            }
        }
        // DJOS_DEMO_BROWSER=<pasta>: abre o browser em tela cheia nessa pasta (teste da tela).
        if let (Some(dir), 70) = (std::env::var_os("DJOS_DEMO_BROWSER"), self.frame) {
            let mut a = self.app.lock();
            a.big_browser = true;
            a.lib.reveal(std::path::Path::new(&dir));
            a.lib.focus = crate::library::Focus::Tracks;
            a.lib.track_sel = 3.min(a.lib.tracks.len().saturating_sub(1));
        }
        // DJOS_DEMO_GRADE: abre o ajuste da grade do deck 1 (teste da tela).
        if self.frame == 100 && std::env::var_os("DJOS_DEMO_GRADE").is_some() {
            self.app.lock().grid_edit = Some(crate::grid::GridEdit::new(0));
        }
        // DJOS_DEMO_GRAVAR=<segundos>: grava o set por esse tempo (teste da gravação).
        if let Some(secs) = std::env::var("DJOS_DEMO_GRAVAR").ok().and_then(|v| v.parse::<u64>().ok()) {
            if self.frame == 60 {
                crate::record::start(&self.app, &self.cmd, self.snap.lock().sample_rate);
            }
            let rec_secs = self.app.lock().rec.active.as_ref().map(|(_, t, _)| t.elapsed().as_secs());
            if rec_secs.is_some_and(|s| s >= secs) {
                crate::record::stop(&self.app, &self.cmd);
            }
        }
        if self.frame == 30 && std::env::var_os("DJOS_DEMO_CONFIG").is_some() {
            {
                let mut a = self.app.lock();
                crate::settings::open(&mut a);
                // DJOS_DEMO_CONFIG=<número da aba> abre nela; sem número, Wi-Fi procurando redes.
                let wifi = crate::settings::Tab::all().iter().position(|t| *t == crate::settings::Tab::Wifi).unwrap_or(0);
                let tab = std::env::var("DJOS_DEMO_CONFIG").ok().and_then(|v| v.parse().ok()).unwrap_or(wifi);
                crate::settings::select_tab(&mut a, tab);
            }
            // Só na aba Wi-Fi aperta o 1º item (procurar redes: só lista, não muda nada).
            if crate::settings::current_tab(&self.app.lock()) == crate::settings::Tab::Wifi {
                crate::settings::activate(&self.app, &self.cmd);
            }
        }
        // DJOS_DEMO_AUTOMIX: liga o automix (teste do automix).
        if std::env::var_os("DJOS_DEMO_AUTOMIX").is_some() {
            ctx.request_repaint();
        }
        if self.frame == 30 && std::env::var_os("DJOS_DEMO_AUTOMIX").is_some() {
            let mut a = self.app.lock();
            let msg = crate::automix::alternar(&mut a, &self.cmd);
            eprintln!("[djos] {msg}");
        }
        if self.frame == 90 && std::env::var_os("DJOS_DEMO_ENTER").is_some() {
            search::submit(&mut self.app.lock());
        }
        if std::env::var_os("DJOS_DEBUG_SNAP").is_some() && self.frame % 60 == 0 {
            let s = *self.snap.lock();
            eprintln!("[snap] quadro {} sr={} deck1 pos={:.0} tocando={} bpm={:.1} rate={:.3} hotcues={}", self.frame, s.sample_rate, s.decks[0].pos, s.decks[0].playing, s.decks[0].bpm, s.decks[0].rate, s.decks[0].hotcues.iter().flatten().count());
        }
        if let Some(path) = std::env::var_os("DJOS_SCREENSHOT") {
            if self.frame == 240 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
            }
            let shot = ctx.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = shot {
                let mut bytes = format!("{} {}\n", img.size[0], img.size[1]).into_bytes();
                for c in &img.pixels {
                    bytes.extend_from_slice(&c.to_array());
                }
                let _ = std::fs::write(&path, bytes);
                eprintln!("[djos] tela salva em {:?}", path);
            }
        }
    }

    /// Salva cue, hotcues e loop 1 s depois da última mudança (gravação em segundo plano).
    fn persist(&mut self, snap: &Snapshot) {
        for d in 0..4 {
            let s = &snap.decks[d];
            if !s.loaded {
                continue;
            }
            let loop_ = match (s.loop_in, s.loop_out) {
                (Some(a), Some(b)) => Some((a, b, s.loop_beats)),
                _ => None,
            };
            let cur: CueState = (s.cue, s.hotcues, loop_);
            let p = &mut self.persist[d];
            if p.gen != s.track_gen {
                // Música nova no deck: o estado atual é o ponto de partida (nada a salvar).
                *p = Persist { gen: s.track_gen, state: Some(cur), changed_at: None };
                continue;
            }
            if p.state != Some(cur) {
                p.state = Some(cur);
                p.changed_at = Some(std::time::Instant::now());
            }
            if p.changed_at.is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(1)) {
                p.changed_at = None;
                let track = self.app.lock().decks[d].track.clone();
                if let Some(t) = track.filter(|t| t.gen == s.track_gen) {
                    let mut saved = crate::store::Saved::from_track(&t);
                    saved.cue = Some(cur.0);
                    saved.hotcues = cur.1;
                    saved.loop_ = cur.2;
                    std::thread::spawn(move || crate::store::save(&t.path, &saved));
                }
            }
        }
    }

    fn overview_for(&mut self, d: usize, t: &Track, width: usize) -> &Overview {
        let fresh = self.overview[d].as_ref().is_some_and(|o| o.gen == t.gen && o.width == width);
        if !fresh {
            let n = t.wave.low.len().max(1);
            let cols = (0..width)
                .map(|x| {
                    let a = x * n / width;
                    let b = ((x + 1) * n / width).max(a + 1).min(n);
                    let mut c = [0u8; 3];
                    for i in a..b {
                        c[0] = c[0].max(t.wave.low[i]);
                        c[1] = c[1].max(t.wave.mid[i]);
                        c[2] = c[2].max(t.wave.high[i]);
                    }
                    c
                })
                .collect();
            self.overview[d] = Some(Overview { gen: t.gen, width, cols });
        }
        self.overview[d].as_ref().unwrap()
    }
}

impl DjOsApp {

    /// Coluna do efeito ao lado da waveform: alavanca, nome, batida e força. Durante a escolha
    /// (FX 1) mostra a lista inteira. Ao toque: alavanca liga/desliga, nome troca, −/+ mudam a batida.
    /// Ajuste da grade de batidas de um deck (BPM, posição das batidas, TAP).
    fn draw_grid_editor(&mut self, ui: &mut egui::Ui, p: &Painter, r: Rect, d: usize, t: &Arc<Track>, s: &DeckSnap) {
        p.rect_filled(r, 8.0, PANEL);
        p.rect_stroke(r, 8.0, Stroke::new(2.0_f32, ACCENT));
        let tp = p.with_clip_rect(r.shrink(6.0));
        text(&tp, r.left_top() + vec2(14.0, 10.0), Align2::LEFT_TOP, format!("GRADE DE BATIDAS · DECK {} · {}", d + 1, t.title), 14.0, ACCENT);
        mono(&tp, r.center_top() + vec2(0.0, 34.0), Align2::CENTER_TOP, format!("{:.2} BPM", t.bpm()), 26.0, TEXT);
        let close = Rect::from_min_size(pos2(r.right() - 116.0, r.top() + 8.0), vec2(104.0, 28.0));
        p.rect_filled(close, 5.0, PANEL2);
        text(p, close.center(), Align2::CENTER_CENTER, "X  FECHAR", 12.0, TEXT);
        let mut changed = false;
        let mut done = ui.interact(close, ui.id().with("grade-fechar"), egui::Sense::click()).clicked();
        let taps = self.app.lock().grid_edit.as_ref().map_or(0, |g| g.taps());
        let tap_label = if taps > 0 && taps < 4 { format!("TAP ({taps})") } else { "TAP".to_string() };
        let rows: [Vec<(String, u8)>; 2] = [
            [("÷2", 0), ("×2/3", 9), ("-1", 1), ("-0.1", 2), ("-0.01", 3), (tap_label.as_str(), 4), ("+0.01", 5), ("+0.1", 6), ("+1", 7), ("×1,5", 10), ("×2", 8)].iter().map(|(s, i)| (s.to_string(), *i)).collect(),
            ["-½ BATIDA", "-10 ms", "-1 ms", "BATIDA AQUI", "+1 ms", "+10 ms", "+½ BATIDA"].iter().enumerate().map(|(i, s)| (s.to_string(), 20 + i as u8)).collect(),
        ];
        let bh = ((r.height() - 90.0) / 2.0 - 8.0).clamp(28.0, 52.0);
        for (ri, row) in rows.iter().enumerate() {
            let y = r.top() + 76.0 + ri as f32 * (bh + 8.0);
            let bw = (r.width() - 24.0 - (row.len() - 1) as f32 * 6.0) / row.len() as f32;
            for (k, (label, id)) in row.iter().enumerate() {
                let b = Rect::from_min_size(pos2(r.left() + 12.0 + k as f32 * (bw + 6.0), y), vec2(bw, bh));
                let main = matches!(*id, 4 | 23);
                p.rect_filled(b, 5.0, if main { ACCENT.gamma_multiply(0.3) } else { PANEL2 });
                p.rect_stroke(b, 5.0, Stroke::new(1.0_f32, if main { ACCENT } else { LINE }));
                text(&p.with_clip_rect(b), b.center(), Align2::CENTER_CENTER, label, 13.0, TEXT);
                if !ui.interact(b, ui.id().with(("grade", *id)), egui::Sense::click()).clicked() {
                    continue;
                }
                changed = true;
                match *id {
                    0 => crate::grid::set_bpm(t, t.bpm() / 2.0),
                    1 => crate::grid::set_bpm(t, t.bpm() - 1.0),
                    2 => crate::grid::set_bpm(t, t.bpm() - 0.1),
                    3 => crate::grid::set_bpm(t, t.bpm() - 0.01),
                    4 => {
                        let bpm = self.app.lock().grid_edit.as_mut().and_then(|g| g.tap(std::time::Instant::now(), s.rate));
                        match bpm {
                            Some(b) => crate::grid::set_bpm(t, (b * 100.0).round() / 100.0),
                            None => changed = false,
                        }
                    }
                    5 => crate::grid::set_bpm(t, t.bpm() + 0.01),
                    6 => crate::grid::set_bpm(t, t.bpm() + 0.1),
                    7 => crate::grid::set_bpm(t, t.bpm() + 1.0),
                    8 => crate::grid::set_bpm(t, t.bpm() * 2.0),
                    // Funk e outros ritmos quebrados às vezes saem com 2/3 do BPM (130 → 86,67).
                    9 => crate::grid::set_bpm_ratio(t, 2.0 / 3.0),
                    10 => crate::grid::set_bpm_ratio(t, 1.5),
                    20 => crate::grid::shift_beats(t, -0.5),
                    21 => crate::grid::shift_secs(t, -0.010),
                    22 => crate::grid::shift_secs(t, -0.001),
                    23 => crate::grid::beat_here(t, s.pos),
                    24 => crate::grid::shift_secs(t, 0.001),
                    25 => crate::grid::shift_secs(t, 0.010),
                    _ => crate::grid::shift_beats(t, 0.5),
                }
            }
        }
        text(
            &tp,
            r.left_bottom() + vec2(14.0, -8.0),
            Align2::LEFT_BOTTOM,
            "TAP: bata 4 vezes no ritmo · ×1,5: 86,67 vira 130 · BATIDA AQUI: põe uma batida onde a música está agora · grava sozinho",
            11.0,
            DIM,
        );
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            done = true;
        }
        if changed {
            // Grava na memória da música (em segundo plano; mantém os cues).
            let (bpm, path) = (t.bpm(), t.path.clone());
            let t = t.clone();
            std::thread::spawn(move || crate::grid::save(&t));
            let mut a = self.app.lock();
            for e in a.lib.tracks.iter_mut().filter(|e| e.path == path) {
                e.bpm = Some(bpm);
            }
        }
        if done {
            self.app.lock().grid_edit = None;
        }
    }

    fn draw_library(&self, ui: &mut egui::Ui, p: &Painter, r: Rect) {
        let mut a = self.app.lock();
        let a_import = a.import.clone();
        let mostrar_fila = a.settings.mostrar_fila;
        let lib = &mut a.lib;
        let row_h = 26.0;
        let gap = 8.0;
        let left_w = (r.width() * 0.27).round();
        let prep_w = if !mostrar_fila || (lib.prepare.is_empty() && lib.focus != Focus::Prepare) { 0.0 } else { (r.width() * 0.22).round() };
        let folders = Rect::from_min_size(r.min, vec2(left_w, r.height()));
        let tracks = Rect::from_min_max(pos2(folders.right() + gap, r.top()), pos2(r.right() - if prep_w > 0.0 { prep_w + gap } else { 0.0 }, r.bottom()));
        let prep = Rect::from_min_max(pos2(tracks.right() + gap, r.top()), r.max);

        let header = |p: &Painter, rr: Rect, title: &str, focused: bool| {
            p.rect_filled(rr, 6.0, PANEL);
            if focused {
                p.rect_stroke(rr, 6.0, Stroke::new(2.0_f32, ACCENT));
            }
            text(p, rr.left_top() + vec2(12.0, 8.0), Align2::LEFT_TOP, title, 12.0, if focused { ACCENT } else { DIM });
        };
        // Janela visível que acompanha a seleção.
        let window = |sel: usize, len: usize, rows: usize| -> std::ops::Range<usize> {
            if len <= rows {
                return 0..len;
            }
            let start = sel.saturating_sub(rows / 2).min(len - rows);
            start..start + rows
        };

        // Pastas.
        header(p, folders, "PASTAS", lib.focus == Focus::Folders);
        let body = Rect::from_min_max(folders.min + vec2(4.0, 28.0), folders.max - vec2(4.0, 100.0));
        let rows = (body.height() / row_h) as usize;
        let fp = p.with_clip_rect(body);
        for (k, i) in window(lib.folder_sel, lib.folders.len(), rows).enumerate() {
            let e = &lib.folders[i];
            let rr = Rect::from_min_size(body.min + vec2(0.0, k as f32 * row_h), vec2(body.width(), row_h - 2.0));
            if i == lib.folder_sel {
                fp.rect_filled(rr, 4.0, if lib.focus == Focus::Folders { ACCENT.gamma_multiply(0.25) } else { PANEL2 });
            }
            let x = rr.left() + 8.0 + e.depth as f32 * 16.0;
            if e.has_children {
                mono(&fp, pos2(x, rr.center().y), Align2::LEFT_CENTER, if e.expanded { "-" } else { "+" }, 14.0, DIM);
            }
            let col = if e.kind.is_virtual() { ACCENT } else { TEXT };
            text(&fp, pos2(x + 14.0, rr.center().y), Align2::LEFT_CENTER, &e.name, 14.0, col);
            let resp = ui.interact(rr, ui.id().with(("pasta", i)), egui::Sense::click());
            if resp.clicked() || resp.double_clicked() {
                // Toque no +/-, de novo na pasta já selecionada ou duplo clique: abre/fecha a árvore.
                let on_toggle = resp.interact_pointer_pos().is_some_and(|pt| pt.x < x + 14.0);
                let toggle = e.has_children && (on_toggle || i == lib.folder_sel || resp.double_clicked());
                lib.focus = Focus::Folders;
                let delta = i as i32 - lib.folder_sel as i32;
                lib.scroll(delta);
                if toggle {
                    lib.open_selected();
                }
            }
        }
        if lib.folders.is_empty() {
            text(&fp, body.center(), Align2::CENTER_CENTER, "Conecte um pendrive ou SSD", 14.0, DIM);
        }

        // Ações (toque): salvar a pasta no sistema, apagar das músicas internas, andamento da cópia.
        let internal = crate::import::internal_dir();
        let sel = lib.selected_path();
        let recdir = crate::record::dir();
        // Gravação selecionada: o primeiro botão copia para o pendrive em vez de importar.
        let is_rec = sel.as_ref().is_some_and(|p| p.starts_with(&recdir) && p.is_file());
        let can_import = lib.focus == Focus::Folders && sel.as_ref().is_some_and(|p| !p.starts_with(&internal) && !p.starts_with(&recdir));
        let can_delete = sel.as_ref().is_some_and(|p| (p.starts_with(&internal) && *p != internal) || (p.starts_with(&recdir) && *p != recdir));
        let first = if is_rec { ("COPIAR P/ PENDRIVE", true, "exportar") } else { ("SALVAR NO SISTEMA", can_import, "importar") };
        let actions = Rect::from_min_max(pos2(folders.left() + 8.0, folders.bottom() - 94.0), folders.max - vec2(8.0, 8.0));
        let bw = (actions.width() - 6.0) / 2.0;
        let mut action: Option<&str> = None;
        for (k, (label, enabled, act)) in [first, ("APAGAR", can_delete, "apagar")].into_iter().enumerate() {
            let b = Rect::from_min_size(pos2(actions.left() + k as f32 * (bw + 6.0), actions.top()), vec2(bw, 40.0));
            p.rect_filled(b, 5.0, if enabled { PANEL2 } else { PANEL });
            p.rect_stroke(b, 5.0, Stroke::new(1.0_f32, if enabled { if act == "apagar" { RED } else { ACCENT } } else { LINE }));
            let bp = p.with_clip_rect(b);
            text(&bp, b.center(), Align2::CENTER_CENTER, label, 12.0, if enabled { TEXT } else { DIM });
            if enabled && ui.interact(b, ui.id().with(("acao", k)), egui::Sense::click()).clicked() {
                action = Some(act);
            }
        }
        let status = Rect::from_min_max(pos2(actions.left(), actions.top() + 48.0), actions.max);
        match &a_import {
            Some(pr) if !pr.finished => {
                let frac = pr.bytes_done as f32 / pr.bytes_total.max(1) as f32;
                let bar = Rect::from_min_size(status.left_bottom() - vec2(0.0, 10.0), vec2(status.width(), 8.0));
                p.rect_filled(bar, 3.0, BG);
                p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * frac, 8.0)), 3.0, ACCENT);
                let sp = p.with_clip_rect(status);
                text(&sp, status.left_top(), Align2::LEFT_TOP, format!("Copiando {}: {}/{}", pr.name, pr.files_done, pr.files_total), 12.0, TEXT);
            }
            _ => {
                text(p, status.left_top(), Align2::LEFT_TOP, "SHIFT + LOAD na pasta: salvar no sistema", 11.0, DIM);
            }
        }

        // Músicas.
        header(p, tracks, &format!("MÚSICAS ({})", lib.tracks.len()), lib.focus == Focus::Tracks);
        let body = Rect::from_min_max(tracks.min + vec2(4.0, 28.0), tracks.max - vec2(4.0, 4.0));
        let rows = (body.height() / row_h) as usize;
        let tp = p.with_clip_rect(body);
        let artist_x = body.left() + body.width() * 0.58;
        for (k, i) in window(lib.track_sel, lib.tracks.len(), rows).enumerate() {
            let e = &lib.tracks[i];
            let rr = Rect::from_min_size(body.min + vec2(0.0, k as f32 * row_h), vec2(body.width(), row_h - 2.0));
            if i == lib.track_sel {
                tp.rect_filled(rr, 4.0, if lib.focus == Focus::Tracks { ACCENT.gamma_multiply(0.25) } else { PANEL2 });
            }
            let cp = tp.with_clip_rect(Rect::from_min_max(rr.min, pos2(artist_x - 10.0, rr.bottom())));
            // Já tocou nesta noite: ✓ e apagadinha (fora das "Tocadas hoje", onde todas tocaram).
            let played = e.when.is_none() && lib.played.contains(&e.path);
            let tx = if played {
                // ✓ desenhado (a fonte não tem o símbolo).
                let c = rr.left_center() + vec2(14.0, 0.0);
                let st = Stroke::new(2.0_f32, ACCENT);
                cp.line_segment([c + vec2(-5.0, 0.0), c + vec2(-1.5, 4.0)], st);
                cp.line_segment([c + vec2(-1.5, 4.0), c + vec2(5.0, -4.5)], st);
                26.0
            } else {
                10.0
            };
            text(&cp, rr.left_center() + vec2(tx, 0.0), Align2::LEFT_CENTER, &e.title, 14.0, if played { DIM } else { TEXT });
            let ap = tp.with_clip_rect(Rect::from_min_max(pos2(artist_x, rr.top()), pos2(rr.right() - 150.0, rr.bottom())));
            text(&ap, pos2(artist_x, rr.center().y), Align2::LEFT_CENTER, &e.artist, 14.0, DIM);
            if let Some(k) = e.key {
                key_badge(&tp, rr.right_center() - vec2(104.0, 0.0), k, 12.0);
            }
            let bpm = e.bpm.filter(|b| *b > 0.0).map_or("--".to_string(), |b| format!("{b:.1}"));
            mono(&tp, rr.right_center() - vec2(52.0, 0.0), Align2::RIGHT_CENTER, bpm, 13.0, if e.bpm.is_some() { ACCENT } else { DIM });
            // Nas "Tocadas hoje", a hora em que tocou no lugar do tipo do arquivo.
            match &e.when {
                Some(w) => mono(&tp, rr.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER, w.clone(), 12.0, ACCENT),
                None => text(&tp, rr.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, &e.ext, 11.0, DIM),
            };
            if ui.interact(rr, ui.id().with(("musica", i)), egui::Sense::click()).clicked() {
                lib.focus = Focus::Tracks;
                lib.track_sel = i;
            }
        }
        if lib.tracks.is_empty() {
            text(&tp, body.center(), Align2::CENTER_CENTER, "Nenhuma música nesta pasta", 14.0, DIM);
        }

        // Preparar.
        if prep_w > 0.0 {
            header(p, prep, "PREPARAR", lib.focus == Focus::Prepare);
            let body = Rect::from_min_max(prep.min + vec2(4.0, 28.0), prep.max - vec2(4.0, 4.0));
            let rows = (body.height() / row_h) as usize;
            let pp = p.with_clip_rect(body);
            for (k, i) in window(lib.prepare_sel, lib.prepare.len(), rows).enumerate() {
                let e = &lib.prepare[i];
                let rr = Rect::from_min_size(body.min + vec2(0.0, k as f32 * row_h), vec2(body.width(), row_h - 2.0));
                if i == lib.prepare_sel && lib.focus == Focus::Prepare {
                    pp.rect_filled(rr, 4.0, ACCENT.gamma_multiply(0.25));
                }
                text(&pp, rr.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, &e.title, 13.0, TEXT);
            }
        }
        // As ações rodam depois de soltar a trava do estado (elas mesmas travam).
        drop(a);
        match action {
            Some("importar") => {
                if let Some(path) = sel {
                    let msg = crate::import::start(&self.app, path);
                    self.app.lock().toast(msg);
                }
            }
            Some("apagar") => self.app.lock().delete_selected(),
            Some("exportar") => {
                if let Some(path) = sel {
                    crate::record::export(&self.app, path);
                }
            }
            _ => {}
        }
    }
}

impl DjOsApp {
    /// Teclado da pesquisa por cima do browser: texto, contagem ao vivo e teclas (dá para tocar).
    fn draw_search(&mut self, ui: &mut egui::Ui, p: &Painter, r: Rect) {
        let mut a = self.app.lock();
        let Some(st) = a.search.clone() else { return };
        if self.search_count.0 != st.query {
            let n = if st.query.trim().is_empty() { 0 } else { a.lib.count_matches(&st.query) };
            self.search_count = (st.query.clone(), n);
        }
        let scanning = a.lib.index.lock().scanning;
        p.rect_filled(r, 8.0, Color32::from_rgba_unmultiplied(9, 11, 14, 245));
        p.rect_stroke(r, 8.0, Stroke::new(2.0_f32, ACCENT));
        let inner = r.shrink(16.0);

        // Campo de texto.
        let field = Rect::from_min_size(inner.min, vec2(inner.width(), 46.0));
        p.rect_filled(field, 6.0, PANEL2);
        let title = match &st.purpose {
            search::Purpose::Search => "PESQUISAR".to_string(),
            search::Purpose::WifiPassword(ssid) => format!("SENHA DE {ssid}"),
        };
        let tp = p.with_clip_rect(Rect::from_min_size(field.min, vec2(100.0, field.height())));
        text(&tp, field.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, title, 12.0, DIM);
        let cursor = if (self.frame / 30) % 2 == 0 { "_" } else { " " };
        mono(p, field.left_center() + vec2(110.0, 0.0), Align2::LEFT_CENTER, format!("{}{cursor}", st.query), 22.0, TEXT);
        let info = if st.purpose != search::Purpose::Search {
            "ENTER conecta".to_string()
        } else if scanning {
            "lendo as músicas…".to_string()
        } else if st.query.trim().is_empty() {
            "digite o nome da música ou do artista".to_string()
        } else {
            format!("{} música(s)", self.search_count.1)
        };
        text(p, field.right_center() - vec2(14.0, 0.0), Align2::RIGHT_CENTER, info, 14.0, ACCENT);

        // Teclas.
        let top = field.bottom() + 12.0;
        let hint_h = 22.0;
        let rows = st.rows();
        let row_h = ((inner.bottom() - top - hint_h) / rows.len() as f32 - 6.0).max(26.0);
        let key_w = (inner.width() - 9.0 * 6.0) / 10.0;
        let mut clicked: Option<&str> = None;
        for (ri, row) in rows.iter().enumerate() {
            let wide = ri == rows.len() - 1;
            let n = row.len() as f32;
            let w = if wide { (inner.width() - (n - 1.0) * 6.0) / n } else { key_w };
            let row_w = row.len() as f32 * (w + 6.0) - 6.0;
            let x0 = inner.left() + (inner.width() - row_w) / 2.0;
            let y = top + ri as f32 * (row_h + 6.0);
            for (ci, key) in row.iter().enumerate() {
                let kr = Rect::from_min_size(pos2(x0 + ci as f32 * (w + 6.0), y), vec2(w, row_h));
                let sel = st.row == ri && st.col == ci;
                p.rect_filled(kr, 5.0, if sel { ACCENT } else { PANEL2 });
                if *key == "ENTER" && !sel {
                    p.rect_stroke(kr, 5.0, Stroke::new(1.5_f32, ACCENT));
                }
                text(p, kr.center(), Align2::CENTER_CENTER, st.label(key), if wide { 15.0 } else { 20.0 }, if sel { BG } else { TEXT });
                if ui.interact(kr, ui.id().with(("tecla", ri, ci)), egui::Sense::click()).clicked() {
                    clicked = Some(key);
                }
            }
        }
        text(
            p,
            pos2(inner.center().x, inner.bottom() - hint_h / 2.0),
            Align2::CENTER_CENTER,
            "BROWSE: girar escolhe · apertar digita   |   pads: 1 cima · 2 baixo · 3 esq · 4 dir · 5 confirma · 6 apaga · 7 espaço · 8 fecha",
            12.0,
            DIM,
        );
        if let Some(k) = clicked {
            if let Some(u) = a.search.as_mut() {
                u.go_to(k);
            }
            search::press_key(&mut a, k);
        }
    }
}

impl DjOsApp {
    /// Tela de configurações: seções com itens; girar o BROWSE escolhe, apertar (ou tocar) muda.
    fn draw_settings(&self, ui: &mut egui::Ui, p: &Painter, r: Rect) {
        use crate::settings::{rows, selectable, tab_summary, Row, Tab};
        let (rows, sel_row, tab, on_tabs, summaries) = {
            let a = self.app.lock();
            let rows = rows(&a);
            let (sel, tab, on_tabs) = a.settings_ui.as_ref().map_or((0, 0, true), |u| (u.sel, u.tab, u.on_tabs));
            let sel_row = if on_tabs { None } else { selectable(&rows).get(sel).copied() };
            let summaries: Vec<String> = Tab::all().iter().map(|t| tab_summary(&a, *t)).collect();
            (rows, sel_row, tab, on_tabs, summaries)
        };
        p.rect_filled(r, 8.0, PANEL);
        p.rect_stroke(r, 8.0, Stroke::new(2.0_f32, ACCENT));
        text(p, r.left_top() + vec2(16.0, 12.0), Align2::LEFT_TOP, "CONFIGURAÇÕES", 18.0, ACCENT);
        text(
            p,
            pos2(r.center().x + 60.0, r.top() + 14.0),
            Align2::CENTER_TOP,
            if on_tabs { "BROWSE: gira = aba · aperta = entra" } else { "BROWSE: gira = item · aperta = escolhe · para cima no 1º = abas" },
            12.0,
            DIM,
        );
        // Fechar (toque); também SHIFT + MASTER CUE, F10 ou Esc.
        let close = Rect::from_min_size(pos2(r.right() - 120.0, r.top() + 8.0), vec2(108.0, 30.0));
        p.rect_filled(close, 5.0, PANEL2);
        text(p, close.center(), Align2::CENTER_CENTER, "X  FECHAR", 13.0, TEXT);
        if ui.interact(close, ui.id().with("config-fechar"), egui::Sense::click()).clicked() {
            crate::settings::close(&mut self.app.lock());
            return;
        }

        // Abas à esquerda.
        let tabs = Rect::from_min_max(r.min + vec2(12.0, 48.0), pos2(r.left() + 250.0, r.bottom() - 12.0));
        let tab_h = ((tabs.height() - 6.0 * 6.0) / Tab::all().len() as f32).min(64.0);
        let mut tab_click = None;
        for (i, t) in Tab::all().iter().enumerate() {
            let tr = Rect::from_min_size(tabs.min + vec2(0.0, i as f32 * (tab_h + 6.0)), vec2(tabs.width(), tab_h));
            let open = i == tab;
            p.rect_filled(tr, 6.0, if open { ACCENT.gamma_multiply(if on_tabs { 0.35 } else { 0.18 }) } else { PANEL2 });
            if open && on_tabs {
                p.rect_stroke(tr, 6.0, Stroke::new(2.0_f32, ACCENT));
            }
            let tp = p.with_clip_rect(tr.shrink(4.0));
            text(&tp, tr.left_center() + vec2(14.0, -9.0), Align2::LEFT_CENTER, t.name(), 15.0, if open { TEXT } else { DIM });
            text(&tp, tr.left_center() + vec2(14.0, 11.0), Align2::LEFT_CENTER, &summaries[i], 12.0, if open { ACCENT } else { DIM });
            if ui.interact(tr, ui.id().with(("config-aba", i)), egui::Sense::click()).clicked() {
                tab_click = Some(i);
            }
        }

        // Itens da aba à direita.
        let full_body = Rect::from_min_max(pos2(tabs.right() + 14.0, r.top() + 48.0), r.max - vec2(12.0, 12.0));
        text(p, full_body.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, Tab::all()[tab].name(), 15.0, ACCENT);
        let full_body = Rect::from_min_max(full_body.min + vec2(0.0, 30.0), full_body.max);
        // Barra de rolagem à direita (arrastar com o mouse ou o dedo).
        let bar = Rect::from_min_max(pos2(full_body.right() - 22.0, full_body.top()), full_body.max);
        let body = Rect::from_min_max(full_body.min, pos2(bar.left() - 8.0, full_body.bottom()));
        let row_h = 40.0;
        let visible = (body.height() / row_h) as usize;
        // Primeira linha mostrada: segue a seleção quando ela muda (BROWSE da REV1) e, no resto do
        // tempo, fica onde o dedo deixou (arrastar a lista para cima e para baixo).
        let max_start = rows.len().saturating_sub(visible);
        let start = {
            let mut st = CONFIG_ROLAGEM.lock();
            if st.2 != tab {
                *st = (0, None, tab, 0.0);
            }
            if sel_row != st.1 {
                st.1 = sel_row;
                if let Some(s) = sel_row {
                    if s < st.0 {
                        st.0 = s;
                    } else if s >= st.0 + visible {
                        st.0 = s + 1 - visible;
                    }
                }
            }
            let (down, origem, dy) = ui.input(|i| (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.delta().y));
            if down && origem.is_some_and(|o| body.contains(o)) {
                st.3 -= dy;
                let passos = (st.3 / row_h).trunc();
                st.3 -= passos * row_h;
                st.0 = (st.0 as i64 + passos as i64).clamp(0, max_start as i64) as usize;
            } else if !down {
                st.3 = 0.0;
            }
            st.0 = st.0.min(max_start);
            st.0
        };
        let bp = p.with_clip_rect(body);
        let mut clicked = None;
        // Slider do limite do fone: valor enquanto o dedo arrasta (grava ao soltar).
        let mut slider: Option<usize> = None;
        static SLIDER_MEXEU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let (dedo, origem, dedo_em) = ui.input(|i| (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.interact_pos()));
        for (k, i) in (start..rows.len().min(start + visible)).enumerate() {
            let rr = Rect::from_min_size(body.min + vec2(0.0, k as f32 * row_h), vec2(body.width(), row_h - 5.0));
            match &rows[i] {
                Row::Header(h) => {
                    text(&bp, rr.left_bottom() + vec2(4.0, -6.0), Align2::LEFT_BOTTOM, *h, 13.0, ACCENT);
                    bp.line_segment([rr.left_bottom(), rr.right_bottom()], Stroke::new(1.0_f32, LINE));
                }
                Row::Info(t) => {
                    text(&bp, rr.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, t, 13.0, DIM);
                }
                Row::Item { label, value, action } => {
                    let sel = Some(i) == sel_row;
                    bp.rect_filled(rr, 5.0, if sel { ACCENT.gamma_multiply(0.25) } else { PANEL2 });
                    if sel {
                        bp.rect_stroke(rr, 5.0, Stroke::new(1.5_f32, ACCENT));
                    }
                    text(&bp, rr.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, label, 16.0, TEXT);
                    text(&bp, rr.right_center() - vec2(14.0, 0.0), Align2::RIGHT_CENTER, value, 14.0, if sel { ACCENT } else { DIM });
                    let tem_barra = *action == crate::settings::Action::FoneLimite;
                    let (x0, x1) = (rr.left() + 330.0, rr.right() - 80.0);
                    // Na linha com barra, só o nome é botão (anda de 4 em 4); a barra é arrastada.
                    let botao = if tem_barra { rr.with_max_x(x0 - 14.0) } else { rr };
                    if ui.interact(botao, ui.id().with(("config", tab, i)), egui::Sense::click()).clicked() {
                        clicked = Some(i);
                    }
                    // Limite do fone: arrastar na barra (50% a 100%). Só vale com o dedo começando nela.
                    if tem_barra {
                        let area = Rect::from_min_max(pos2(x0 - 12.0, rr.top()), pos2(x1 + 12.0, rr.bottom()));
                        let n = value.trim_end_matches('%').parse::<f32>().unwrap_or(100.0);
                        let f = ((n - 50.0) / 50.0).clamp(0.0, 1.0);
                        let y = rr.center().y;
                        bp.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(4.0_f32, LINE));
                        bp.line_segment([pos2(x0, y), pos2(x0 + (x1 - x0) * f, y)], Stroke::new(4.0_f32, ACCENT));
                        bp.circle_filled(pos2(x0 + (x1 - x0) * f, y), 10.0, ACCENT);
                        if dedo && origem.is_some_and(|o| area.contains(o)) {
                            if let Some(pt) = dedo_em {
                                let f = ((pt.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
                                slider = Some((50.0 + f * 50.0).round() as usize);
                            }
                        }
                    }
                }
            }
        }
        if rows.is_empty() {
            text(&bp, body.center_top() + vec2(0.0, 30.0), Align2::CENTER_TOP, "Nada para ajustar aqui.", 14.0, DIM);
        }
        let sel_list = selectable(&rows);
        let n = sel_list.len();
        // Roda do mouse: sobre as abas troca de aba; sobre a lista anda um item por "clique".
        let over_tabs = ui.rect_contains_pointer(tabs);
        let mut steps = 0;
        if over_tabs || ui.rect_contains_pointer(full_body) {
            let acc = self.wheel.get() - ui.input(|i| i.raw_scroll_delta.y);
            steps = (acc / 40.0).trunc() as i32;
            self.wheel.set(acc - steps as f32 * 40.0);
        }
        let mut jump = None;
        if rows.len() > visible && n > 1 {
            // A barra mostra o pedaço da lista que está na tela.
            let frac = if max_start > 0 { start as f32 / max_start as f32 } else { 0.0 };
            let shown = visible as f32 / rows.len() as f32;
            let th = (bar.height() * shown).max(30.0);
            let thumb = Rect::from_min_size(pos2(bar.left(), bar.top() + (bar.height() - th) * frac), vec2(bar.width(), th));
            bp.rect_filled(bar, 7.0, PANEL2);
            bp.rect_filled(thumb.shrink(2.0), 6.0, ACCENT.gamma_multiply(0.7));
            let resp = ui.interact(bar, ui.id().with("config-barra"), egui::Sense::click_and_drag());
            if let Some(pt) = resp.interact_pointer_pos() {
                let f = ((pt.y - bar.top() - th / 2.0) / (bar.height() - th)).clamp(0.0, 1.0);
                jump = Some((f * (n - 1) as f32).round() as usize);
            }
        }
        let mut a = self.app.lock();
        if let Some(n) = slider {
            if a.settings.fone_limite != n {
                a.settings.fone_limite = n;
                self.cmd.send(Cmd::FoneLimite(n as f32 / 100.0));
                SLIDER_MEXEU.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        } else if !dedo && SLIDER_MEXEU.swap(false, std::sync::atomic::Ordering::Relaxed) {
            a.settings.save();
        }
        if let Some(i) = tab_click {
            crate::settings::select_tab(&mut a, i);
        }
        if steps != 0 || jump.is_some() {
            if !over_tabs {
                crate::settings::focus_tabs(&mut a, false);
            } else {
                crate::settings::focus_tabs(&mut a, true);
            }
            match jump {
                Some(j) => {
                    if let Some(u) = a.settings_ui.as_mut() {
                        u.sel = j;
                    }
                }
                None => crate::settings::scroll(&mut a, steps),
            }
        }
        if let Some(i) = clicked {
            let pos = sel_list.iter().position(|&x| x == i).unwrap_or(0);
            if let Some(u) = a.settings_ui.as_mut() {
                u.on_tabs = false;
                u.sel = pos;
            }
            drop(a);
            crate::settings::activate(&self.app, &self.cmd);
        }
    }
}

#[cfg(not(target_os = "android"))]
impl DjOsApp {
    /// Só no PC: `DJOS_FOTO=arquivo.ppm` salva a tela depois de ~2 s e fecha (para conferir o
    /// desenho sem a central). `DJOS_TELA=config` ou `browser` abre essa tela antes.
    fn foto(&mut self, ctx: &egui::Context) {
        let Ok(arquivo) = std::env::var("DJOS_FOTO") else { return };
        let quadro = ctx.cumulative_pass_nr();
        if quadro == 5 {
            let mut a = self.app.lock();
            match std::env::var("DJOS_TELA").as_deref() {
                Ok("config") => crate::settings::open(&mut a),
                Ok("browser") => a.big_browser = true,
                _ => {}
            }
        }
        if quadro == 120 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        ctx.request_repaint();
        let imagem = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = imagem {
            let mut dados = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
            for c in &img.pixels {
                dados.extend_from_slice(&[c.r(), c.g(), c.b()]);
            }
            let _ = std::fs::write(&arquivo, dados);
            std::process::exit(0);
        }
    }
}

impl eframe::App for DjOsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Músicas descartadas pelo motor são liberadas aqui, fora da thread de áudio.
        while self.trash.pop().is_ok() {}
        #[cfg(not(target_os = "android"))]
        self.foto(ctx);
        self.diagnostics(ctx);
        let snap = *self.snap.lock();
        self.persist(&snap);
        self.keyboard(ctx, &snap);

        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG)).show(ctx, |ui| {
            let full = ui.max_rect();
            let p = ui.painter_at(full);
            let (bt_mode, bt_status) = {
                let a = self.app.lock();
                (a.bt_mode, a.bt_status.clone())
            };
            let (side, fx_pick, zoom_idx, big, tracks, loading, midi, audio, toast, sampler_names, scratch_names) = {
                let mut a = self.app.lock();
                a.lib.tick();
                // "Combina com o deck N": o deck tocando no ar mais alto no fader.
                let no_ar = (0..crate::shared::NUM_DECKS)
                    .filter(|&d| snap.decks[d].playing && snap.decks[d].loaded && !snap.decks[d].live && snap.decks[d].bpm > 0.0)
                    .max_by(|&x, &y| (snap.decks[x].no_ar, snap.decks[x].fader).partial_cmp(&(snap.decks[y].no_ar, snap.decks[y].fader)).unwrap_or(std::cmp::Ordering::Equal));
                let referencia = no_ar.and_then(|d| {
                    let t = a.decks[d].track.as_ref()?;
                    let key = crate::key::from_raw(t.key).map(|k| crate::key::transpor(k, snap.decks[d].key_shift as i32));
                    Some(crate::library::Referencia { deck: d, path: t.path.clone(), bpm: snap.decks[d].bpm, key })
                });
                a.lib.atualizar_combina(referencia);
                let automix = a.automix.is_some();
                a.lib.atualizar_fila(automix);
                // Fechou o browser: a pré-escuta para (não fica tocando esquecida no fone).
                if !a.big_browser {
                    crate::preescuta::parar(&self.cmd);
                }
                let dt = self.history_at.elapsed().as_secs_f32();
                self.history_at = std::time::Instant::now();
                crate::history::tick(&mut a, &snap, dt);
                a.snap_tela = snap;
                crate::automix::tick(&mut a, &snap, &self.cmd, &self.loader, dt as f64);
                if a.automix.is_some() || a.decks.iter().any(|m| m.loading.is_some()) {
                    // Ligado e esperando (carregando, nada tocando): a tela continua chamando.
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
                if self.resume_at.elapsed() > Duration::from_secs(2) {
                    self.resume_at = std::time::Instant::now();
                    crate::resume::save(&a, &snap, &mut self.resume_saved);
                }
                a.commit_fx_picks(&self.cmd);
                a.tick_browse_hold();
                if a.toast.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(3)) {
                    a.toast = None;
                }
                (
                    a.side,
                    [0, 1].map(|u| a.fx_pick[u].map(|(k, _)| (a.fx_pick_slot[u], k))),
                    a.wave_zoom,
                    a.big_browser,
                    a.decks.iter().map(|m| m.track.clone()).collect::<Vec<_>>(),
                    a.decks.iter().map(|m| m.loading.as_deref().map(crate::app::carregando)).collect::<Vec<_>>(),
                    a.midi_status.clone(),
                    a.audio_status.clone(),
                    a.toast.as_ref().map(|(m, _)| m.clone()),
                    a.samples.iter().map(|t| t.as_ref().map(|t| t.title.clone())).collect::<Vec<_>>(),
                    a.scratch.iter().map(|t| t.as_ref().map(|t| t.title.clone())).collect::<Vec<_>>(),
                )
            };

            // Barra superior (em todas as telas).
            let nav_on = big && crate::navegador::is_on(&self.app.lock());
            // Na central a barra de cima fica também no browser (toque: BROWSER, CONFIG, GRAVAR
            // sempre à mão). No Linux ela sumia no browser em tela cheia.
            let top = Rect::from_min_size(full.min, vec2(full.width(), 34.0));
            {
                p.rect_filled(top, 0.0, PANEL);
                // Tudo em fila da esquerda para a direita, para não encavalar com a tela ampliada.
                let logo = text(&p, top.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, "DJ OS", 18.0, ACCENT);
                let botao = |x: f32, w: f32| Rect::from_min_size(pos2(x, top.top() + 4.0), vec2(w, 26.0));
                // Botão do browser (tela de toque: no Linux é o BROWSE da REV1 ou a tecla B).
                // Funcionam como abas: com o CONFIG aberto, BROWSER fecha o CONFIG e abre o browser.
                let (cfg_aberto, browser_aberto) = {
                    let a = self.app.lock();
                    (a.settings_ui.is_some(), a.big_browser && a.settings_ui.is_none())
                };
                let brr = botao(logo.right() + 20.0, 110.0);
                p.rect_filled(brr, 5.0, if browser_aberto { Color32::from_rgb(40, 90, 200) } else { PANEL2 });
                text(&p, brr.center(), Align2::CENTER_CENTER, "BROWSER", 12.0, TEXT);
                if ui.interact(brr, ui.id().with("browser"), egui::Sense::click()).clicked() {
                    let mut a = self.app.lock();
                    if a.settings_ui.is_some() {
                        crate::settings::close(&mut a);
                        a.big_browser = true;
                    } else {
                        a.big_browser = !a.big_browser;
                    }
                }
                // Botão das configurações.
                let cfg = botao(brr.right() + 8.0, 96.0);
                p.rect_filled(cfg, 5.0, if cfg_aberto { Color32::from_rgb(40, 90, 200) } else { PANEL2 });
                text(&p, cfg.center(), Align2::CENTER_CENTER, "CONFIG", 12.0, TEXT);
                if ui.interact(cfg, ui.id().with("config"), egui::Sense::click()).clicked() {
                    crate::settings::toggle(&mut self.app.lock());
                }
                // Botão de gravar o set: vermelho com o tempo enquanto grava.
                let recr = botao(cfg.right() + 8.0, 104.0);
                let rec_since = self.app.lock().rec.active.as_ref().map(|(_, t, _)| t.elapsed().as_secs());
                match rec_since {
                    Some(s) => {
                        p.rect_filled(recr, 5.0, RED);
                        let blink = if (self.frame / 30) % 2 == 0 { "●" } else { " " };
                        mono(&p, recr.center(), Align2::CENTER_CENTER, format!("{blink} {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60), 12.0, TEXT);
                    }
                    None => {
                        p.rect_filled(recr, 5.0, PANEL2);
                        p.circle_filled(recr.left_center() + vec2(18.0, 0.0), 5.0, RED);
                        text(&p, recr.center() + vec2(8.0, 0.0), Align2::CENTER_CENTER, "GRAVAR", 12.0, TEXT);
                    }
                }
                if ui.interact(recr, ui.id().with("gravar"), egui::Sense::click()).clicked() {
                    crate::record::toggle(&self.app, &self.cmd, snap.sample_rate);
                }
                // Botão do automix: laranja ligado (com a barra da mixagem em andamento).
                let amr = botao(recr.right() + 8.0, 104.0);
                let am = crate::automix::estado(&self.app.lock());
                p.rect_filled(amr, 5.0, if am.is_some() { ORANGE } else { PANEL2 });
                if let Some(Some(t)) = am {
                    p.rect_filled(Rect::from_min_size(amr.left_bottom() - vec2(0.0, 4.0), vec2(amr.width() * t as f32, 4.0)), 0.0, TEXT);
                }
                text(&p, amr.center(), Align2::CENTER_CENTER, "AUTOMIX", 12.0, if am.is_some() { BG } else { TEXT });
                if ui.interact(amr, ui.id().with("automix"), egui::Sense::click()).clicked() {
                    let mut a = self.app.lock();
                    let msg = crate::automix::alternar(&mut a, &self.cmd);
                    a.toast(msg);
                }
                let relogio = mono(&p, amr.right_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, chrono::Local::now().format("%H:%M").to_string(), 18.0, TEXT);
                // Botão do Bluetooth (só no aparelho): tocar alterna desligado → master → retorno.
                let btr = Rect::from_min_size(pos2(top.left() + 150.0, top.top() + 4.0), vec2(250.0, 26.0));
                let on = bt_mode != crate::bluetooth::BtMode::Off;
                if crate::app::aparelho() {
                p.rect_filled(btr, 5.0, if on { Color32::from_rgb(40, 90, 200) } else { PANEL2 });
                let bp = p.with_clip_rect(btr);
                text(&bp, btr.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, &bt_status, 12.0, if on { TEXT } else { DIM });
                if ui.interact(btr, ui.id().with("bt"), egui::Sense::click()).clicked() {
                    let mut a = self.app.lock();
                    a.bt_mode = a.bt_mode.next();
                    a.settings.bt_mode = a.bt_mode;
                    a.settings.save();
                    a.bt_status = format!("BT {} · procurando…", a.bt_mode.name());
                }
                }
                // Áudio parado: o motor ainda não rodou nenhum bloco depois de 3 s.
                let audio_dead = snap.sample_rate == 0.0 && self.frame > 180;
                // Na barra só o resumo; o texto completo fica em CONFIG → ÁUDIO.
                let audio = if audio.starts_with(crate::pw_out::NO_OUTPUT) || audio.starts_with("SEM ÁUDIO") || audio.contains("FONE SEM SOM") {
                    audio
                } else if audio.contains("DDJ-REV1") {
                    "Áudio: DDJ-REV1".to_string()
                } else if audio.is_empty() || audio.contains("abrindo") {
                    audio
                } else {
                    "Áudio: saída da central (sem fone)".to_string()
                };
                let audio = if audio_dead { format!("ÁUDIO PARADO · {audio}") } else { audio };
                let midi_ok = midi.contains("conectada") && !midi.contains("des");
                // Cortado no relógio quando a tela está ampliada (não passa por cima de nada).
                let livre = Rect::from_min_max(pos2(relogio.right() + 12.0, top.top()), pos2(top.right() - 150.0, top.bottom()));
                let largura = |t: &str, tam: f32| p.layout_no_wrap(t.to_string(), FontId::proportional(letra(tam)), TEXT).size().x;
                let midi = if largura(&midi, 13.0) <= livre.width() {
                    midi
                } else {
                    // Sem espaço: só "REV1", verde ligada e laranja desligada.
                    "REV1".to_string()
                };
                let mr = text(&p.with_clip_rect(livre), top.right_center() - vec2(150.0, 0.0), Align2::RIGHT_CENTER, &midi, 13.0, if midi_ok { ACCENT } else { ORANGE });
                // Estado do áudio entre o relógio e a controladora, cortado se não couber.
                let no_out = audio.starts_with(crate::pw_out::NO_OUTPUT);
                let ar = Rect::from_min_max(pos2(relogio.right() + 16.0, top.top()), pos2(mr.left() - 16.0, top.bottom()));
                let col = if audio_dead { RED } else if no_out { ORANGE } else { DIM };
                // Só aparece inteiro (cortado ficava ilegível); o texto completo está em CONFIG → ÁUDIO.
                if largura(&audio, 12.0) <= ar.width() || audio_dead {
                    text(&p.with_clip_rect(ar), pos2(ar.right(), top.center().y), Align2::RIGHT_CENTER, &audio, 12.0, col);
                }
                // Limitador trabalhando (baixou mais de 0,3 dB): "LIM" por 1 s ao lado do medidor.
                if snap.master_limit > 0.0 && snap.master_limit < 0.966 {
                    self.lim_until = std::time::Instant::now() + Duration::from_secs(1);
                }

                for (i, v) in snap.master_peak.iter().enumerate() {
                    let m = Rect::from_min_size(pos2(top.right() - 140.0, top.top() + 9.0 + i as f32 * 9.0), vec2(126.0, 6.0));
                    p.rect_filled(m, 2.0, BG);
                    let lvl = v.clamp(0.0, 1.0);
                    let c = if lvl > 0.95 { RED } else if lvl > 0.7 { ORANGE } else { ACCENT };
                    p.rect_filled(Rect::from_min_size(m.min, vec2(m.width() * lvl, 6.0)), 2.0, c);
                }
                // "LIM" por cima dos medidores (sem disputar espaço com o texto da controladora).
                if std::time::Instant::now() < self.lim_until {
                    let lr = Rect::from_center_size(pos2(top.right() - 77.0, top.center().y), vec2(40.0, 18.0));
                    p.rect_filled(lr, 3.0, ORANGE);
                    text(&p, lr.center(), Align2::CENTER_CENTER, "LIM", 12.0, BG);
                }
            }

            let pad = 8.0;
            let gap = 6.0;
            // Sem rodapé de atalhos: na central não há teclado.
            let footer_h = 0.0;
            let body = Rect::from_min_max(pos2(full.left() + pad, top.bottom() + gap), pos2(full.right() - pad, full.bottom() - footer_h - 4.0));

            let (settings_open, search_open, palette, scale) = {
                let a = self.app.lock();
                (a.settings_ui.is_some(), a.search.is_some(), a.settings.palette, a.settings.scale)
            };
            PALETTE.store(palette, std::sync::atomic::Ordering::Relaxed);
            skin::garantir(&self.app.lock().settings.skin);
            let is_light = {
                let a = self.app.lock();
                std::env::var("DJOS_MODO_LEVE").is_ok_and(|v| v == "1")
                    || match a.settings.light_mode {
                        1 => true,
                        2 => false,
                        _ => weak_gpu(&a.gpu),
                    }
            };
            LIGHT.store(is_light, std::sync::atomic::Ordering::Relaxed);
            // "Tamanho da letra": só as letras crescem; a tela fica sempre em 100% (sem o pulo de
            // tamanho ao trocar de tela).
            let fator = crate::settings::SCALES[scale.min(crate::settings::SCALES.len() - 1)];
            LETRA.store((fator * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed);
            if (ctx.zoom_factor() - 1.0).abs() > 0.001 {
                ctx.set_zoom_factor(1.0);
            }
            if settings_open {
                self.draw_settings(ui, &p, body);
                if search_open {
                    self.draw_search(ui, &p, body);
                }
            } else if !big {
                // Tela principal (src/ui/principal.rs): 2 ou 4 decks, estilo equipamento de cabine.
                let zoom = ZOOMS[zoom_idx.min(ZOOMS.len() - 1)];
                let _ = (&sampler_names, &scratch_names);
                self.draw_principal(ui, &p, body, &snap, side, &tracks, &loading, fx_pick, zoom);
            } else {
                // Browser novo (estilo cabine): em teste, até ser aprovado.
                if nav_on {
                    self.draw_navegador(ui, &p, body, &snap, &tracks);
                } else {
                    self.draw_library(ui, &p, body);
                }
                if self.app.lock().search.is_some() {
                    self.draw_search(ui, &p, body);
                }
            }

            let foot = Rect::from_min_max(pos2(full.left(), full.bottom() - footer_h), full.max);
            p.rect_filled(foot, 0.0, PANEL);
            if footer_h > 0.0 { text(
                &p,
                foot.left_center() + vec2(12.0, 0.0),
                Align2::LEFT_CENTER,
                if nav_on {
                    "Browser: setas cima/baixo andam · Tab pastas/músicas · Enter abre a pasta · 1-4 ou clicar no deck carrega · dois cliques abre/carrega · Ctrl+F pesquisa · B fecha"
                } else {
                    "Teclado: B browser · Ctrl+F pesquisa · 1-4 carregar · Z/M play · X/N cue · S/K sync · F1-F4 / F5-F8 efeito · Q/P keylock · C/J reverse · V/H freio · Ctrl+U quantize · F filtro · Ctrl+P salva a fila · Delete tira da fila · Ctrl+A automix · F10 configurações · +/- zoom · setas esq/dir crossfader"
                },
                11.0,
                DIM,
            ); }
            if let Some(msg) = toast {
                let g = p.layout_no_wrap(msg, FontId::proportional(letra(16.0)), TEXT);
                let tr = Rect::from_center_size(pos2(full.center().x, full.bottom() - 60.0), g.size() + vec2(32.0, 18.0));
                p.rect_filled(tr, 8.0, PANEL2);
                p.rect_stroke(tr, 8.0, Stroke::new(1.0_f32, ACCENT));
                p.galley(tr.min + vec2(16.0, 9.0), g, TEXT);
            }
        });
        // Modo leve: no máximo 30 quadros por segundo (espera o resto dos 33 ms aqui mesmo, o que
        // funciona em qualquer sistema de janelas; o áudio roda em outra thread e não espera).
        if light() {
            let frame = Duration::from_millis(33);
            let el = self.last_frame.elapsed();
            if el < frame {
                std::thread::sleep(frame - el);
            }
        }
        self.last_frame = std::time::Instant::now();
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::weak_gpu;

    #[test]
    fn detecta_placa_fraca() {
        assert!(weak_gpu("Mesa Intel(R) HD Graphics 3000 (SNB GT2)"));
        assert!(weak_gpu("llvmpipe (LLVM 17.0.6, 256 bits)"));
        assert!(!weak_gpu("Mesa Intel(R) Iris(R) Xe Graphics (ADL GT2)"));
        assert!(!weak_gpu(""), "sem informação: modo normal");
    }
}
