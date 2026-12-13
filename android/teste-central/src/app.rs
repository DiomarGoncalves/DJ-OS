//! Tela e áudio do teste: o motor do DJ OS tocando dois decks pela REV1 (ou pela saída que der),
//! com os mesmos cenários de `som_aguenta_o_show`, e uma tela egui com waveform rolando para medir
//! o FPS.
use crate::engine::fx::FxKind;
use crate::engine::Engine;
use crate::shared::{Cmd, CmdTx, SharedSnap, Snapshot};
use crate::track::{self, Track};
use ndk::audio::{AudioCallbackResult, AudioContentType, AudioDirection, AudioFormat, AudioPerformanceMode, AudioSharingMode, AudioStream, AudioStreamBuilder, AudioUsage};
use oboe::{AudioDeviceDirection, AudioDeviceInfo, AudioDeviceType};
use eframe::egui::{self, Color32, Pos2, Stroke};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Instant;

/// Taxa usada quando não há som (música de teste sintética).
const FS_PADRAO: u32 = 44_100;

/// Carga do motor medida dentro do callback de áudio.
#[derive(Default)]
pub struct Stats {
    pub(crate) busy_ns: AtomicU64,
    pub(crate) audio_ns: AtomicU64,
    pub(crate) max_ns: AtomicU64,
    pub(crate) quadros: AtomicU64,
    pub(crate) blocos: AtomicU64,
    pub(crate) xruns: AtomicU64,
}

type Slot = Arc<Mutex<Option<Engine>>>;

pub(crate) struct Audio {
    /// Saída pelo Android (AAudio); `None` quando o som vai direto pela USB da REV1.
    pub(crate) stream: Option<AudioStream>,
    pub(crate) descricao: String,
    /// Conexão USB com a REV1 (fica aberta enquanto o app roda).
    pub(crate) _usb: Option<jni::objects::GlobalRef>,
}

/// Saídas que o Android oferece, com canais e taxas (o que responde a pergunta dos 4 canais).
fn saidas() -> Vec<AudioDeviceInfo> {
    AudioDeviceInfo::request(AudioDeviceDirection::Output).unwrap_or_default()
}

fn descrever(d: &AudioDeviceInfo) -> String {
    format!("#{} {} ({:?}): canais {:?}, taxas {:?}", d.id, d.product_name, d.device_type, d.channel_counts, d.sample_rates)
}

fn eh_rev1(d: &AudioDeviceInfo) -> bool {
    let n = d.product_name.to_uppercase();
    matches!(d.device_type, AudioDeviceType::UsbDevice | AudioDeviceType::UsbHeadset) || n.contains("DDJ") || n.contains("REV1")
}

/// Abre o som no AAudio: modo de baixa latência, taxa nativa do aparelho (a central mixa em
/// 44,1 kHz; pedir 48 kHz joga o som no caminho lento, com reamostragem). Tenta a REV1 com 4
/// canais (master + fone), depois com 2, depois a saída padrão.
fn iniciar_audio(cmds: rtrb::Consumer<Cmd>, trash: rtrb::Producer<Arc<Track>>, snap: SharedSnap, stats: Arc<Stats>) -> Result<Audio, String> {
    let mut tentativas: Vec<(Option<AudioDeviceInfo>, i32)> = Vec::new();
    for d in saidas().into_iter().filter(eh_rev1) {
        tentativas.push((Some(d.clone()), 4));
        tentativas.push((Some(d), 2));
    }
    tentativas.push((None, 2));
    let slot: Slot = Arc::new(Mutex::new(None));
    let mut partes = Some((cmds, trash));
    let mut erro = String::from("nenhuma saída de áudio");
    for (dev, canais) in tentativas {
        let s2 = slot.clone();
        let st = stats.clone();
        let mut b = AudioStreamBuilder::new()
            .map_err(|e| e.to_string())?
            .direction(AudioDirection::Output)
            .performance_mode(AudioPerformanceMode::LowLatency)
            .sharing_mode(AudioSharingMode::Shared)
            .usage(AudioUsage::Media)
            .content_type(AudioContentType::Music)
            .format(AudioFormat::PCM_Float)
            .channel_count(canais)
            .data_callback(Box::new(move |stream, dados, quadros| {
                let t0 = Instant::now();
                let ch = stream.channel_count() as usize;
                let out = unsafe { std::slice::from_raw_parts_mut(dados as *mut f32, quadros as usize * ch) };
                if let Some(e) = s2.lock().as_mut() {
                    e.process(out, ch);
                } else {
                    out.fill(0.0);
                }
                let ns = t0.elapsed().as_nanos() as u64;
                let q = quadros as u64;
                let dur = q * 1_000_000_000 / stream.sample_rate().max(1) as u64;
                st.busy_ns.fetch_add(ns, Relaxed);
                st.audio_ns.fetch_add(dur, Relaxed);
                // Pior bloco em milésimos do tempo dele.
                st.max_ns.fetch_max(ns * 1000 / dur.max(1), Relaxed);
                st.quadros.store(q, Relaxed);
                st.blocos.fetch_add(1, Relaxed);
                st.xruns.store(stream.x_run_count().max(0) as u64, Relaxed);
                AudioCallbackResult::Continue
            }))
            .error_callback(Box::new(|_, e| log::error!("erro no áudio: {e:?}")));
        if let Some(d) = &dev {
            b = b.device_id(d.id);
        }
        let nome = dev.as_ref().map(|d| d.product_name.clone()).unwrap_or_else(|| "padrão".into());
        let stream = match b.open_stream() {
            Ok(s) => s,
            Err(e) => {
                erro = format!("{nome} {canais}ch: {e:?}");
                log::warn!("tentativa de áudio falhou: {erro}");
                continue;
            }
        };
        let (c, t) = partes.take().expect("motor");
        *slot.lock() = Some(Engine::new(stream.sample_rate() as f64, c, t, snap.clone()));
        if let Err(e) = stream.request_start() {
            erro = format!("{nome} {canais}ch: {e:?}");
            log::warn!("tentativa de áudio falhou: {erro}");
            partes = slot.lock().take().map(Engine::into_parts);
            continue;
        }
        // Latência: começa com 2 blocos no buffer; `ajustar_buffer` aumenta se der falha.
        let _ = stream.set_buffer_size_in_frames(stream.frames_per_burst() * 2);
        let ch = stream.channel_count();
        let descricao = format!(
            "{nome} · {ch} canais · {} Hz · {:?} · bloco {}{}",
            stream.sample_rate(),
            stream.performance_mode(),
            stream.frames_per_burst(),
            if ch >= 4 { " · master 1-2, fone 3-4" } else { " · SEM saída de fone" }
        );
        log::info!("áudio: {descricao}");
        return Ok(Audio { stream: Some(stream), descricao, _usb: None });
    }
    Err(erro)
}

/// Picos para desenhar a waveform (100 por segundo).
fn picos(t: &Track) -> Vec<f32> {
    let passo = (t.sr / 100.0).max(1.0) as usize;
    (0..t.frames / passo)
        .map(|i| {
            let a = i * passo;
            let b = (a + passo).min(t.frames);
            (a..b).map(|f| t.data[2 * f].abs().max(t.data[2 * f + 1].abs())).fold(0.0f32, f32::max)
        })
        .collect()
}

/// Músicas para o teste: as primeiras que achar no aparelho ou no pendrive (só leitura).
fn achar_musicas() -> Vec<PathBuf> {
    fn varrer(dir: &Path, fundo: usize, out: &mut Vec<PathBuf>) {
        if fundo > 4 || out.len() >= 2 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut itens: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        itens.sort();
        for p in itens {
            if out.len() >= 2 {
                return;
            }
            if p.is_dir() {
                varrer(&p, fundo + 1, out);
            } else if matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(), Some("mp3" | "flac" | "m4a" | "wav" | "ogg")) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for raiz in ["/storage", "/sdcard/Music", "/sdcard/Download"] {
        varrer(Path::new(raiz), 0, &mut out);
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Cenario {
    SemEfeito,
    EqFiltroEfeito,
    TresEfeitos,
    KeylockPitch,
}

pub struct Teste {
    cmd: CmdTx,
    midi: Arc<crate::usb_midi::EstadoMidi>,
    snap: SharedSnap,
    stats: Arc<Stats>,
    audio: Result<Audio, String>,
    saidas: Vec<String>,
    decks: [Arc<Mutex<Option<(String, Arc<Vec<f32>>)>>>; 2],
    cenario: Cenario,
    crossfader: f32,
    // medidas
    quadros: Vec<f32>,
    ultimo: Instant,
    janela: Instant,
    carga: f32,
    pico_ms: f32,
    ultimo_busy: u64,
    ultimo_audio: u64,
    ultimas_falhas: u64,
}

impl Teste {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        cc.egui_ctx.set_pixels_per_point(1.4);
        let snap: SharedSnap = Arc::new(Mutex::new(Snapshot::default()));
        let (tx, rx) = rtrb::RingBuffer::new(4096);
        let (trash_tx, mut trash_rx) = rtrb::RingBuffer::<Arc<Track>>::new(64);
        std::thread::spawn(move || loop {
            while trash_rx.pop().is_ok() {}
            std::thread::sleep(std::time::Duration::from_millis(500));
        });
        let stats = Arc::new(Stats::default());
        let saidas = saidas().iter().map(descrever).collect();
        // REV1 ligada (e com permissão de USB): som direto por ela, 4 canais. Senão, pelo Android.
        let audio = match crate::usb_audio::tentar(rx, trash_tx, snap.clone(), stats.clone()) {
            Ok(a) => Ok(a),
            Err(((rx, trash_tx), motivo)) => {
                log::info!("som pela USB da REV1: {motivo}");
                iniciar_audio(rx, trash_tx, snap.clone(), stats.clone())
            }
        };
        let cmd = CmdTx::new(tx);
        let midi = Arc::new(crate::usb_midi::EstadoMidi::default());
        crate::usb_midi::iniciar(midi.clone(), cmd.clone());
        let decks: [Arc<Mutex<Option<(String, Arc<Vec<f32>>)>>>; 2] = Default::default();

        // Carrega as músicas em segundo plano; sem música, usa a batida sintética do teste.
        let (c2, d2) = (cmd.clone(), decks.clone());
        std::thread::spawn(move || {
            let achadas = achar_musicas();
            for d in 0..2 {
                let t = achadas.get(d).and_then(|p| track::load(p, true).ok()).unwrap_or_else(|| track::synthetic(60.0, FS_PADRAO as f64, 124.0 + d as f64 * 4.0, 0.25));
                let nome = achadas.get(d).map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string()).unwrap_or_else(|| "batida de teste".into());
                let t = Arc::new(t);
                *d2[d].lock() = Some((nome, Arc::new(picos(&t))));
                c2.send(Cmd::Load { deck: d, track: t });
                c2.send(Cmd::Fader { deck: d, v: 1.0 });
            }
        });
        Self {
            cmd,
            midi,
            snap,
            stats,
            audio,
            saidas,
            decks,
            cenario: Cenario::SemEfeito,
            crossfader: 0.5,
            quadros: Vec::new(),
            ultimo: Instant::now(),
            janela: Instant::now(),
            carga: 0.0,
            pico_ms: 0.0,
            ultimo_busy: 0,
            ultimo_audio: 0,
            ultimas_falhas: 0,
        }
    }

    fn aplicar(&mut self, c: Cenario) {
        self.cenario = c;
        for d in 0..2 {
            for slot in 0..3 {
                self.cmd.send(Cmd::FxActive { deck: d, slot, on: false });
            }
            self.cmd.send(Cmd::Keylock { deck: d, on: false });
            self.cmd.send(Cmd::Tempo { deck: d, v: 0.5 });
            self.cmd.send(Cmd::Eq { deck: d, band: 0, v: 0.5 });
            self.cmd.send(Cmd::Eq { deck: d, band: 2, v: 0.5 });
            self.cmd.send(Cmd::Filter { deck: d, v: 0.5 });
            match c {
                Cenario::SemEfeito => {}
                Cenario::EqFiltroEfeito | Cenario::TresEfeitos => {
                    self.cmd.send(Cmd::Eq { deck: d, band: 0, v: 0.3 });
                    self.cmd.send(Cmd::Eq { deck: d, band: 2, v: 0.7 });
                    self.cmd.send(Cmd::Filter { deck: d, v: 0.3 });
                    self.cmd.send(Cmd::FxKind { deck: d, slot: 0, kind: if d == 0 { FxKind::Echo } else { FxKind::Reverb } });
                    self.cmd.send(Cmd::FxActive { deck: d, slot: 0, on: true });
                    self.cmd.send(Cmd::FxLevel { deck: d, slot: 0, v: 0.6 });
                    if c == Cenario::TresEfeitos {
                        for (slot, kind) in [(1, FxKind::Reverb), (2, FxKind::Flanger)] {
                            self.cmd.send(Cmd::FxKind { deck: d, slot, kind });
                            self.cmd.send(Cmd::FxActive { deck: d, slot, on: true });
                            self.cmd.send(Cmd::FxLevel { deck: d, slot, v: 0.6 });
                        }
                    }
                }
                Cenario::KeylockPitch => {
                    self.cmd.send(Cmd::Keylock { deck: d, on: true });
                    self.cmd.send(Cmd::Tempo { deck: d, v: 0.8 });
                }
            }
        }
    }

    /// Uma vez por segundo: se apareceu falha (underrun), põe mais um bloco no buffer.
    fn ajustar_buffer(&mut self) {
        let Ok(a) = &self.audio else { return };
        let f = self.stats.xruns.load(Relaxed);
        if f > self.ultimas_falhas {
            let Some(s) = a.stream.as_ref() else { return };
            let novo = s.buffer_size_in_frames() + s.frames_per_burst();
            if novo <= s.buffer_capacity_in_frames() {
                let _ = s.set_buffer_size_in_frames(novo);
                log::warn!("falha no som: buffer agora {novo} quadros");
            }
        }
        self.ultimas_falhas = f;
    }

    fn medir(&mut self) {
        let agora = Instant::now();
        self.quadros.push(agora.duration_since(self.ultimo).as_secs_f32());
        self.ultimo = agora;
        if self.quadros.len() > 120 {
            self.quadros.remove(0);
        }
        if agora.duration_since(self.janela).as_secs_f32() >= 1.0 {
            self.janela = agora;
            let b = self.stats.busy_ns.load(Relaxed);
            let a = self.stats.audio_ns.load(Relaxed);
            let (db, da) = (b - self.ultimo_busy, a - self.ultimo_audio);
            self.carga = if da > 0 { db as f32 / da as f32 * 100.0 } else { 0.0 };
            self.pico_ms = self.stats.max_ns.swap(0, Relaxed) as f32 / 10.0;
            self.ajustar_buffer();
            self.ultimo_busy = b;
            self.ultimo_audio = a;
        }
    }

    fn fps(&self) -> f32 {
        let s: f32 = self.quadros.iter().sum();
        if s > 0.0 { self.quadros.len() as f32 / s } else { 0.0 }
    }
}

impl eframe::App for Teste {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.medir();
        let snap = self.snap.lock().clone();
        egui::TopBottomPanel::top("topo").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("DJ OS · teste da central");
                ui.separator();
                ui.label(format!("tela: {:.0} FPS", self.fps()));
                ui.separator();
                let cor = if self.carga < 60.0 { Color32::LIGHT_GREEN } else if self.carga < 85.0 { Color32::YELLOW } else { Color32::LIGHT_RED };
                ui.colored_label(cor, format!("motor: {:.0}% do tempo · pior bloco {:.0}% · bloco {} quadros · falhas {}", self.carga, self.pico_ms, self.stats.quadros.load(Relaxed), self.stats.xruns.load(Relaxed)));
            });
            match &self.audio {
                Ok(a) => match &a.stream {
                    Some(st) => {
                        let b = st.buffer_size_in_frames();
                        ui.label(format!("som: {} · buffer {b} ({:.0} ms)", a.descricao, b as f32 * 1000.0 / st.sample_rate().max(1) as f32))
                    }
                    None => ui.label(format!("som: {}", a.descricao)),
                },
                Err(e) => ui.colored_label(Color32::LIGHT_RED, format!("som: não abriu ({e})")),
            };
            let total = self.midi.total.load(Relaxed);
            let ultimas: Vec<String> = self.midi.ultimas.lock().iter().take(4).cloned().collect();
            ui.label(format!("REV1/MIDI: {} · {} mensagens · {}", self.midi.status.lock(), total, ultimas.join(" | ")));
            let arq = self.midi.arquivo.lock().clone();
            if !arq.is_empty() {
                ui.label(format!("gravando em {arq}"));
            }
        });
        egui::TopBottomPanel::bottom("baixo").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Cenário:");
                for (c, nome) in [
                    (Cenario::SemEfeito, "sem efeito"),
                    (Cenario::EqFiltroEfeito, "EQ + filtro + efeito"),
                    (Cenario::TresEfeitos, "3 efeitos por deck"),
                    (Cenario::KeylockPitch, "keylock com pitch"),
                ] {
                    if ui.selectable_label(self.cenario == c, nome).clicked() {
                        self.aplicar(c);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Crossfader");
                if ui.add(egui::Slider::new(&mut self.crossfader, 0.0..=1.0).show_value(false)).changed() {
                    self.cmd.send(Cmd::Crossfader(self.crossfader));
                }
            });
            egui::CollapsingHeader::new("Saídas de som que o Android oferece").show(ui, |ui| {
                for s in &self.saidas {
                    ui.monospace(s);
                }
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            let alto = (ui.available_height() / 2.0 - 8.0).max(60.0);
            for d in 0..2 {
                let ds = snap.decks[d];
                let info = self.decks[d].lock().clone();
                ui.horizontal(|ui| {
                    let nome = info.as_ref().map(|i| i.0.clone()).unwrap_or_else(|| "carregando…".into());
                    if ui.button(if ds.playing { "⏸ Pausar" } else { "▶ Tocar" }).clicked() {
                        self.cmd.send(Cmd::PlayToggle(d));
                    }
                    ui.label(format!("Deck {} · {} · {:.1} s", d + 1, nome, if ds.sr > 0.0 { ds.pos / ds.sr } else { 0.0 }));
                });
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), alto - 30.0), egui::Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, 6.0, Color32::from_gray(18));
                if let Some((_, pk)) = info {
                    // 100 picos por segundo; mostra ~8 s, uma linha por pixel, centrada na posição.
                    let centro = if ds.sr > 0.0 { ds.pos / ds.sr * 100.0 } else { 0.0 };
                    let largura = rect.width() as usize;
                    let meio_y = rect.center().y;
                    let cor = if d == 0 { Color32::from_rgb(60, 160, 255) } else { Color32::from_rgb(255, 120, 60) };
                    // Uma malha só (2 triângulos por coluna): bem mais leve que uma linha por pixel.
                    let mut m = egui::Mesh::default();
                    for x in 0..largura {
                        let i = centro + (x as f64 - largura as f64 / 2.0) * 800.0 / largura as f64;
                        if i < 0.0 || i as usize >= pk.len() {
                            continue;
                        }
                        let h = (pk[i as usize] * rect.height() * 0.48).max(0.5);
                        let xx = rect.left() + x as f32;
                        m.add_colored_rect(egui::Rect::from_min_max(Pos2::new(xx, meio_y - h), Pos2::new(xx + 1.0, meio_y + h)), cor);
                    }
                    p.add(m);
                    p.line_segment([Pos2::new(rect.center().x, rect.top()), Pos2::new(rect.center().x, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
                }
            }
        });
        ctx.request_repaint();
    }
}
