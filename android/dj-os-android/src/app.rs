//! Estado do aplicativo compartilhado entre a tela e a controladora, e o carregador de músicas.

use crate::engine::fx::FxKind;
use crate::library::Library;
use crate::shared::{Cmd, CmdTx, NUM_DECKS, SAMPLER_SLOTS};
use crate::track::{self, Track};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Tempo sem clicar no FX 1 até o efeito mostrado virar o efeito do deck.
pub const FX_PICK_DELAY: Duration = Duration::from_millis(1000);

/// Tempo segurando o BROWSE para abrir a pesquisa.
pub const BROWSE_HOLD: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum PadMode {
    #[default]
    HotCue,
    AutoLoop,
    Tracking,
    Sampler,
    BeatJump,
    Roll,
    Trans,
    ScratchBank,
}

impl PadMode {
    /// Na ordem das notas dos pads da REV1 (0x00 hot cue … 0x70 scratch bank).
    pub const ALL: [PadMode; 8] = [
        PadMode::HotCue,
        PadMode::AutoLoop,
        PadMode::Tracking,
        PadMode::Sampler,
        PadMode::BeatJump,
        PadMode::Roll,
        PadMode::Trans,
        PadMode::ScratchBank,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PadMode::HotCue => "HOT CUE",
            PadMode::AutoLoop => "AUTO LOOP",
            PadMode::Tracking => "TRACKING",
            PadMode::Sampler => "SAMPLER",
            PadMode::BeatJump => "BEAT JUMP",
            PadMode::Roll => "ROLL",
            PadMode::Trans => "TRANS",
            PadMode::ScratchBank => "SCRATCH BANK",
        }
    }

}

/// Rodando no aparelho (a ISO do DJ OS) ou num computador comum? No aparelho o DJ OS cuida do
/// sistema (Wi-Fi, Bluetooth, firmware, desligar); no PC isso é do sistema do computador e não se
/// mexe. `DJOS_APARELHO=1` força o modo aparelho (testes).
pub fn aparelho() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // Android: o sistema da central cuida de Wi-Fi, Bluetooth e desligar (por enquanto).
    *A.get_or_init(|| !cfg!(target_os = "android") && (std::env::var_os("DJOS_APARELHO").is_some() || std::path::Path::new("/etc/dj-os-versao").exists()))
}

#[derive(Default)]
pub struct DeckMeta {
    pub track: Option<Arc<Track>>,
    pub loading: Option<String>,
}

pub struct AppState {
    pub lib: Library,
    pub decks: Vec<DeckMeta>,
    /// Deck ativo em cada lado da controladora: esquerda 0 ou 2, direita 1 ou 3.
    pub side: [usize; 2],
    /// Efeito sendo escolhido com o botão FX 1 em cada lado (esquerda, direita): o efeito mostrado
    /// e a hora do último clique. Vira o efeito do deck depois de `FX_PICK_DELAY` sem clicar.
    pub fx_pick: [Option<(FxKind, Instant)>; 2],
    /// Em qual efeito (slot) do lado vai entrar a escolha de `fx_pick` (no modo normal, sempre 0).
    pub fx_pick_slot: [usize; 2],
    /// Modo REV1 original: efeitos escolhidos (botões FX 1/2/3 acesos) e alavanca de cada lado.
    pub fx_sel: [[bool; crate::shared::FX_SLOTS]; 2],
    pub fx_lever: [bool; 2],
    /// Último efeito aceso de cada lado: é nele que SHIFT + FX mexe (tipo e batida).
    pub fx_ultimo: [usize; 2],
    /// Quanto do processador o som está usando (%), medido pela tela a cada meio segundo.
    pub carga: f32,
    /// Medidas seguidas no limite.
    carga_cheia: u8,
    pub pad_mode: [PadMode; NUM_DECKS],
    pub shift: bool,
    pub master_cue: bool,
    pub big_browser: bool,
    /// Configurações salvas e a tela de configurações (aberta ou não).
    pub settings: crate::settings::Settings,
    pub settings_ui: Option<crate::settings::SettingsUi>,
    /// Bluetooth: modo (desligado, master, retorno), texto de estado e atraso do master com fio.
    pub bt_mode: crate::bluetooth::BtMode,
    pub bt_status: String,
    pub phone_status: String,
    pub fw: crate::firmware::FwState,
    pub rec: crate::record::RecState,
    /// Retrato do motor no último quadro da tela (para as FUNÇÕES das configurações).
    pub snap_tela: crate::shared::Snapshot,
    /// Automix ligado (toca e mistura sozinho).
    pub automix: Option<crate::automix::Automix>,
    pub history: crate::history::Tracker,
    /// Ajuste da grade aberto (tocar no BPM do deck).
    pub grid_edit: Option<crate::grid::GridEdit>,
    /// Última aba das configurações (abre nela de novo).
    pub settings_tab: usize,
    /// Nome da placa de vídeo (para o modo leve automático).
    pub gpu: String,
    pub bt_delay_ms: f32,
    /// Cópia de pasta para as músicas internas (andamento).
    pub import: Option<crate::import::ImportProgress>,
    /// Apagar pedido: o que e quando (precisa confirmar em 4 s).
    pub delete_armed: Option<(PathBuf, Instant)>,
    /// Nível de zoom da waveform (índice em `ui::ZOOMS`).
    pub wave_zoom: usize,
    /// Teclado da pesquisa aberto (com o texto digitado e a tecla em destaque).
    pub search: Option<crate::search::SearchUi>,
    /// BROWSE apertado desde quando, e se já virou "segurar" (abre a pesquisa).
    pub browse_down: Option<Instant>,
    pub browse_long: bool,
    pub toast: Option<(String, Instant)>,
    pub samples: Vec<Option<Arc<Track>>>,
    pub scratch: Vec<Option<Arc<Track>>>,
    /// Música original guardada enquanto um sample do scratch bank está no deck.
    pub scratch_saved: Vec<Option<(Arc<Track>, f64)>>,
    pub midi_status: String,
    pub audio_status: String,
}

/// Com efeitos juntos: acima de `CARGA_MAX` não entra mais um; acima de `CARGA_SOLTA` os extras saem.
pub const CARGA_MAX: f32 = 85.0;
pub const CARGA_SOLTA: f32 = 93.0;
/// Peso de um efeito a mais num deck, em % do processador. Medido na central em 29/12 com keylock e
/// pitch nos dois decks (bloco de 10,7 ms): 7,97 ms; com FLANGER a mais em cada deck 9,80 (8,5% por
/// deck); com o REVERB também 10,67 (4% por deck). Vale o mais pesado.
pub const PESO_FX: f32 = 9.0;

impl AppState {
    pub fn new() -> Self {
        let settings = crate::settings::Settings::load();
        Self {
            lib: Library::new(),
            decks: (0..NUM_DECKS).map(|_| DeckMeta::default()).collect(),
            side: [0, 1],
            fx_pick: [None, None],
            fx_pick_slot: [0, 0],
            fx_sel: [[true, false, false]; 2],
            fx_lever: [false, false],
            fx_ultimo: [0, 0],
            carga: 0.0,
            carga_cheia: 0,
            pad_mode: [PadMode::HotCue; NUM_DECKS],
            shift: false,
            master_cue: false,
            big_browser: false,
            settings_ui: None,
            bt_mode: settings.bt_mode,
            bt_status: "BT desligado".into(),
            phone_status: "desligado".into(),
            fw: Default::default(),
            rec: Default::default(),
            snap_tela: Default::default(),
            automix: None,
            history: Default::default(),
            grid_edit: None,
            settings_tab: 0,
            gpu: String::new(),
            bt_delay_ms: std::env::var("DJOS_BT_ATRASO_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(settings.bt_delay_ms),
            settings,
            import: None,
            delete_armed: None,
            wave_zoom: 2,
            search: None,
            browse_down: None,
            browse_long: false,
            toast: None,
            samples: vec![None; SAMPLER_SLOTS],
            scratch: vec![None; SAMPLER_SLOTS],
            scratch_saved: vec![None; NUM_DECKS],
            midi_status: "procurando controladora…".into(),
            audio_status: String::new(),
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    /// Segurar o BROWSE por `BROWSE_HOLD` abre a pesquisa (chamado a cada quadro da tela).
    pub fn tick_browse_hold(&mut self) {
        if let Some(t) = self.browse_down {
            if !self.browse_long && t.elapsed() >= BROWSE_HOLD && self.settings_ui.is_none() {
                self.browse_long = true;
                crate::search::open(self);
            }
        }
    }

    /// Soltou o BROWSE: toque curto alterna pastas/músicas (ou digita a tecla, com o teclado aberto).
    pub fn browse_released(&mut self) {
        let was_long = self.browse_long;
        self.browse_down = None;
        self.browse_long = false;
        if was_long {
            return;
        }
        if self.search.is_some() {
            crate::search::press(self);
        } else if !self.big_browser && self.settings.browse_gira == 1 {
            // Modo zoom: na tela principal, apertar o BROWSE abre o browser.
            self.big_browser = true;
        } else {
            self.lib.toggle_focus();
        }
    }

    /// Apagar (das músicas internas) em dois toques: o primeiro avisa, o segundo apaga.
    pub fn delete_selected(&mut self) {
        let Some(path) = self.lib.selected_path() else { return };
        let allowed = [crate::import::internal_dir(), crate::record::dir()].iter().any(|r| path.starts_with(r) && path != *r);
        if !allowed {
            self.toast("Só dá para apagar o que está nas músicas internas ou nas gravações");
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let confirmed = self.delete_armed.as_ref().is_some_and(|(p, t)| *p == path && t.elapsed() < Duration::from_secs(4));
        if !confirmed {
            self.delete_armed = Some((path, Instant::now()));
            self.toast(format!("Apagar \"{name}\"? Aperte de novo para confirmar"));
            return;
        }
        self.delete_armed = None;
        match crate::import::delete_internal(&path) {
            Ok(()) => {
                self.lib.force_reload();
                self.toast(format!("\"{name}\" apagado"));
            }
            Err(e) => self.toast(format!("Não apagou: {e}")),
        }
    }

    /// Medida nova do processador. No limite por 1 s com efeitos juntos, fica só o último de cada
    /// lado: melhor perder um efeito do que o som picotar.
    pub fn mediu_carga(&mut self, carga: f32, cmd: &CmdTx) {
        self.carga = carga;
        self.carga_cheia = if carga > CARGA_SOLTA { self.carga_cheia + 1 } else { 0 };
        let juntos = |u: usize| self.fx_lever[u] && self.fx_sel[u].iter().filter(|s| **s).count() > 1;
        if self.carga_cheia < 2 || !(juntos(0) || juntos(1)) {
            return;
        }
        self.carga_cheia = 0;
        for u in 0..2 {
            for slot in (0..crate::shared::FX_SLOTS).filter(|&i| i != self.fx_ultimo[u]) {
                cmd.send(Cmd::FxActive { deck: self.side[u], slot, on: false });
            }
            self.fx_sel[u] = std::array::from_fn(|i| i == self.fx_ultimo[u]);
        }
        self.toast("Processador no limite: ficou só o último efeito, para o som não falhar".to_string());
    }

    /// Confirma as escolhas de efeito que ficaram paradas por `FX_PICK_DELAY`.
    pub fn commit_fx_picks(&mut self, cmd: &CmdTx) {
        for side in 0..2 {
            if let Some((kind, t)) = self.fx_pick[side] {
                if t.elapsed() >= FX_PICK_DELAY {
                    self.fx_pick[side] = None;
                    cmd.send(Cmd::FxKind { deck: self.side[side], slot: self.fx_pick_slot[side], kind });
                }
            }
        }
    }
}

pub type SharedApp = Arc<Mutex<AppState>>;

/// Pasta do sistema na casa do usuário (samples, scratch bank, configurações).
pub use dj_os_analise::data_dir;

/// Nome da música que está carregando, com o andamento ("Set longo (45%)", "… (analisando)").
pub fn carregando(nome: &str) -> String {
    match track::ABRINDO_PCT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => nome.to_string(),
        100 => format!("{nome} (analisando)"),
        p => format!("{nome} ({p}%)"),
    }
}

/// Casar o tom (KEY SYNC): quantos semitons o deck `d` precisa mudar para combinar com o outro
/// deck tocando (o mais alto no fader). `None`: sem tom analisado ou ninguém tocando.
pub fn casar_tom(app: &AppState, snap: &crate::shared::Snapshot, d: usize) -> Option<f64> {
    use crate::key;
    let minha = app.decks.get(d)?.track.as_ref().and_then(|t| key::from_raw(t.key))?;
    let outro = (0..NUM_DECKS)
        .filter(|&o| o != d && snap.decks[o].playing && snap.decks[o].loaded && !snap.decks[o].live)
        // Quem está no ar (crossfader) vale mais que quem só está tocando no fone.
        .filter(|&o| snap.decks[o].no_ar || !snap.decks.iter().enumerate().any(|(x, s)| x != d && s.no_ar))
        .filter(|&o| app.decks[o].track.as_ref().is_some_and(|t| key::from_raw(t.key).is_some()))
        .max_by(|&a, &b| snap.decks[a].fader.total_cmp(&snap.decks[b].fader))?;
    let alvo = key::from_raw(app.decks[outro].track.as_ref()?.key)?;
    let alvo = key::transpor(alvo, snap.decks[outro].key_shift as i32);
    Some(key::casar(minha, alvo) as f64)
}

/// Comandos de tom de um deck: +1, -1, zera ou casa com o outro deck (mensagem para a tela).
pub fn comando_tom(app: &mut AppState, snap: &crate::shared::Snapshot, cmd: &CmdTx, d: usize, qual: Tom) {
    let atual = snap.decks[d].key_shift;
    let novo = match qual {
        Tom::Mais => (atual + 1.0).min(6.0),
        Tom::Menos => (atual - 1.0).max(-6.0),
        Tom::Zero => 0.0,
        Tom::Casar => match casar_tom(app, snap, d) {
            Some(s) => s,
            None => {
                app.toast("Casar o tom: precisa do tom das duas músicas e do outro deck tocando");
                return;
            }
        },
    };
    cmd.send(Cmd::KeyShift { deck: d, semis: novo });
    let tom = app.decks[d].track.as_ref().and_then(|t| crate::key::from_raw(t.key)).map(|k| crate::key::label(crate::key::transpor(k, novo as i32)));
    app.toast(format!("Deck {}: tom {:+} {}", d + 1, novo as i32, tom.map_or(String::new(), |t| format!("({t})"))));
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tom {
    Mais,
    Menos,
    Zero,
    Casar,
}

/// O sistema se chamava "Diomar XDJ": a pasta de dados antiga (~/DiomarXDJ) vira ~/DJOS.
pub fn migrate_old_data_dir() {
    let new = data_dir();
    let old = new.with_file_name("DiomarXDJ");
    if old.is_dir() && !new.exists() {
        match std::fs::rename(&old, &new) {
            Ok(()) => eprintln!("[djos] dados movidos de {} para {}", old.display(), new.display()),
            Err(e) => eprintln!("[djos] não moveu {}: {e}", old.display()),
        }
    }
}

enum Job {
    /// `resume`: posição (frames) para voltar depois de um travamento.
    Deck { deck: usize, path: PathBuf, resume: Option<f64> },
    Banks,
}

/// Decodifica e analisa músicas em segundo plano.
#[derive(Clone)]
pub struct Loader {
    tx: mpsc::Sender<Job>,
    snap: crate::shared::SharedSnap,
}

impl Loader {
    pub fn start(app: SharedApp, cmd: CmdTx, snap: crate::shared::SharedSnap) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("carregador".into())
            .spawn(move || {
                // Abrir e analisar uma música (um set de 50 min leva ~30 s num notebook antigo)
                // nunca disputa o processador com o som nem com a tela.
                crate::import::low_priority();
                for job in rx {
                    match job {
                        Job::Deck { deck, path, resume } => load_deck(&app, &cmd, deck, &path, resume),
                        Job::Banks => load_banks(&app),
                    }
                }
            })
            .expect("thread do carregador");
        let l = Self { tx, snap };
        let _ = l.tx.send(Job::Banks);
        l
    }

    /// Trava do LOAD (como nas CDJs): o deck está tocando no ar (fader aberto) e a opção está
    /// ligada. Avisa na tela.
    pub fn travado(&self, app: &mut AppState, deck: usize) -> bool {
        if deck >= NUM_DECKS || !app.settings.trava_load {
            return false;
        }
        let s = self.snap.lock().decks[deck];
        let no_ar = s.no_ar;
        if no_ar {
            app.toast(format!("Deck {} tocando no ar: LOAD travado (pare o deck, ou feche o fader ou o crossfader dele)", deck + 1));
        }
        no_ar
    }

    pub fn load_deck(&self, app: &mut AppState, deck: usize, path: PathBuf) {
        if deck >= NUM_DECKS || self.travado(app, deck) {
            return;
        }
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        app.decks[deck].loading = Some(name);
        let _ = self.tx.send(Job::Deck { deck, path, resume: None });
    }

    /// Recarrega uma música e volta para `pos` (retomar depois de um travamento).
    pub fn resume_deck(&self, app: &mut AppState, deck: usize, path: PathBuf, pos: f64) {
        if deck >= NUM_DECKS {
            return;
        }
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        app.decks[deck].loading = Some(name);
        let _ = self.tx.send(Job::Deck { deck, path, resume: Some(pos) });
    }

}

/// LOAD rápido de uma música já analisada (waveform, tom e volume guardados): abre só o começo
/// e o resto por trás, sem analisar nada. Análise com o BPM do detector antigo: toca com a grade
/// guardada e mede de novo depois de abrir tudo (só troca a grade se for o conserto do 2/3).
fn abrir_rapido(path: &std::path::Path, s: &crate::store::Saved) -> Option<Arc<Track>> {
    if s.key == crate::key::RAW_UNKNOWN || s.loudness.is_nan() || s.low.is_empty() || crate::store::formato_de_teste(path) {
        return None;
    }
    let cached = (track::Waveform { low: s.low.clone(), mid: s.mid.clone(), high: s.high.clone() }, s.bpm, s.first_beat, s.key, s.loudness);
    let depois: Option<Box<dyn FnOnce(&Arc<Track>, Vec<f32>) + Send>> = (!s.bpm_atual()).then(|| {
        let p = path.to_path_buf();
        Box::new(move |t: &Arc<Track>, data: Vec<f32>| {
            let (bpm, fb) = track::medir_bpm(&data, t.sr);
            drop(data);
            // Lê de novo: um cue marcado enquanto abria não se perde.
            let Some(atual) = crate::store::load(&p) else { return };
            if atual.bpm_atual() {
                return;
            }
            let (novo, conserto) = atual.com_bpm_medido(bpm, fb);
            if conserto {
                t.set_grid(novo.bpm, novo.first_beat);
                eprintln!("[djos] BPM consertado: {:.2} → {:.2} ({})", atual.bpm, novo.bpm, t.display_name());
            }
            crate::store::save(&p, &novo);
        }) as Box<dyn FnOnce(&Arc<Track>, Vec<f32>) + Send>
    });
    match track::abrir_aos_poucos(path, cached, s.cue.unwrap_or(s.first_beat), depois) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("[djos] LOAD rápido não deu ({e}): abrindo inteira");
            None
        }
    }
}

fn load_deck(app: &SharedApp, cmd: &CmdTx, deck: usize, path: &std::path::Path, resume: Option<f64>) {
    let started = Instant::now();
    let mut saved = crate::store::load(path);
    // Voltando de um travamento abre inteira (a posição pode estar longe do começo).
    if let Some(t) = saved.as_ref().filter(|_| resume.is_none()).and_then(|s| abrir_rapido(path, s)) {
        eprintln!("[djos] deck {}: {} ({:.1} BPM, {:.0} ms, rápido)", deck + 1, t.display_name(), t.bpm(), started.elapsed().as_secs_f64() * 1000.0);
        let s = saved.expect("saved");
        let mut a = app.lock();
        a.decks[deck].track = Some(t.clone());
        a.decks[deck].loading = None;
        a.scratch_saved[deck] = None;
        cmd.send(Cmd::Load { deck, track: t });
        cmd.send(Cmd::RestoreCues { deck, cue: s.cue, hotcues: s.hotcues, loop_: s.loop_ });
        return;
    }
    // Primeira vez de uma música de pendrive do rekordbox: grade, tom e cues dele.
    let loaded = match saved.is_none().then(|| crate::rekordbox::load_track(path)).flatten() {
        Some(r) => r.map(|(t, s)| {
            crate::store::save(path, &s);
            saved = Some(s);
            t
        }),
        None => {
            // BPM medido por um detector antigo: NaN = mede de novo (os cues ficam).
            let cached = saved.as_ref().map(|s| (track::Waveform { low: s.low.clone(), mid: s.mid.clone(), high: s.high.clone() }, if s.bpm_atual() { s.bpm } else { f64::NAN }, s.first_beat, s.key, s.loudness));
            track::load_cached(path, true, cached)
        }
    };
    match loaded {
        Ok(t) => {
            let t = Arc::new(t);
            match &saved {
                // Primeira vez: guarda a análise para abrir rápido nas próximas.
                None => crate::store::save(path, &crate::store::Saved::from_track(&t)),
                // Análise de antes do tom/volume existirem ou com o BPM do detector antigo: guarda o
                // que foi calculado agora (mantém os cues).
                Some(s) if s.key != t.key || s.loudness.is_nan() != t.loudness.is_nan() || !s.bpm_atual() || crate::store::formato_de_teste(path) => {
                    // Só troca a grade guardada se for o conserto do 2/3 (funk em 86,66).
                    let novo = if s.bpm_atual() { crate::store::Saved { key: t.key, loudness: t.loudness, ..s.clone() } } else { s.com_bpm_remedido(&t) };
                    if (s.bpm - novo.bpm).abs() > 0.05 {
                        eprintln!("[djos] BPM consertado: {:.2} → {:.2} ({})", s.bpm, novo.bpm, t.display_name());
                    }
                    crate::store::save(path, &novo)
                }
                _ => {}
            }
            eprintln!(
                "[djos] deck {}: {} ({:.1} BPM, {:.0} ms)",
                deck + 1,
                t.display_name(),
                t.bpm(),
                started.elapsed().as_secs_f64() * 1000.0
            );
            let mut a = app.lock();
            a.decks[deck].track = Some(t.clone());
            a.decks[deck].loading = None;
            a.scratch_saved[deck] = None;
            cmd.send(Cmd::Load { deck, track: t });
            if let Some(s) = saved {
                cmd.send(Cmd::RestoreCues { deck, cue: s.cue, hotcues: s.hotcues, loop_: s.loop_ });
            }
            if let Some(pos) = resume {
                cmd.send(Cmd::SetPos { deck, pos });
            }
        }
        Err(e) => {
            let mut a = app.lock();
            a.decks[deck].loading = None;
            a.toast(format!("Não deu para carregar: {e}"));
        }
    }
}

/// Carrega os samples (pasta `samples`) e o scratch bank (pasta `scratch`), 8 de cada.
fn load_banks(app: &SharedApp) {
    for (dir, is_scratch) in [("samples", false), ("scratch", true)] {
        let base = data_dir().join(dir);
        let _ = std::fs::create_dir_all(&base);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&base)
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect())
            .unwrap_or_default();
        files.sort();
        let loaded: Vec<Option<Arc<Track>>> = (0..SAMPLER_SLOTS)
            .map(|i| files.get(i).and_then(|p| track::load(p, is_scratch).ok()).map(Arc::new))
            .collect();
        let mut a = app.lock();
        if is_scratch {
            a.scratch = loaded;
        } else {
            a.samples = loaded;
        }
    }
}
