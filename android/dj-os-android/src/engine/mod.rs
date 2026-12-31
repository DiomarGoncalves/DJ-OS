//! Motor de áudio: roda dentro da thread de áudio, sem alocar memória nem travar.

pub mod deck;
pub use dj_os_analise::dsp;
pub mod fx;
pub mod keylock;
pub mod plate;
pub mod rmx;
#[cfg(test)]
mod tests;

use crate::shared::{Cmd, SharedSnap, Snapshot, NUM_DECKS, SAMPLER_SLOTS};
use crate::track::Track;
use deck::Deck;
use dsp::{soft_clip, Limiter, Smooth};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

/// Medidor de CONFIG → ÁUDIO (bits de f32): posição do botão do fone que chegou da controladora
/// (NaN = nunca chegou) e o pico do que sai no fone e no master, com queda lenta.
pub static MEDIDOR_FONE_BOTAO: AtomicU32 = AtomicU32::new(0x7FC0_0000);
pub static MEDIDOR_FONE_PICO: AtomicU32 = AtomicU32::new(0);
pub static MEDIDOR_MASTER_PICO: AtomicU32 = AtomicU32::new(0);

fn medir(a: &AtomicU32, pico: f32) {
    let velho = f32::from_bits(a.load(Relaxed));
    a.store(pico.max(velho * 0.995).to_bits(), Relaxed);
}

const BLOCK: usize = 64;

struct Voice {
    track: Option<Arc<Track>>,
    pos: f64,
    playing: bool,
}

pub struct Engine {
    fs: f64,
    /// Play na batida: ao dar PLAY com outro deck tocando, a música entra na fase dele.
    smart_play: bool,
    decks: Vec<Deck>,
    cmds: rtrb::Consumer<Cmd>,
    trash: rtrb::Producer<Arc<Track>>,
    snap: SharedSnap,
    xf: Smooth,
    master: Smooth,
    /// Posição do botão MASTER e o modo de reforço (+6 dB), para recalcular o ganho.
    master_v: f32,
    master_reforco: bool,
    /// Posição do botão do fone e se o reforço está ligado.
    fone_v: f32,
    fone_reforco: bool,
    fone_limite: f32,
    /// MASTER só na controladora: o ganho digital fica no máximo, o botão age só no aparelho.
    master_fixo: bool,
    hp: Smooth,
    hp_mix: Smooth,
    lim_master: Limiter,
    /// Quanto de cada deck vai para o CUE do fone (sobe e desce em ~10 ms ao apertar o CUE).
    pfl_g: [Smooth; NUM_DECKS],
    lim_phones: Limiter,
    voices: Vec<Voice>,
    pre: [[[f32; 2]; BLOCK]; NUM_DECKS],
    post: [[[f32; 2]; BLOCK]; NUM_DECKS],
    master_peak: [f32; 2],
    /// Pico do fone desde a última publicação (para o medidor).
    fone_pico: f32,
    bt: Option<rtrb::Producer<[f32; 2]>>,
    rec: Option<rtrb::Producer<[f32; 2]>>,
    bt_source: u8,
    xf_curve: u8,
    /// Lado de cada deck no crossfader (0 A, 1 fora, 2 B).
    xf_side: [u8; NUM_DECKS],
    hp_split: bool,
    line_in: Option<LineIn>,
    /// Pré-escuta do browser (só no fone, por cima do que o fone já toca).
    preview: Option<rtrb::Consumer<[f32; 2]>>,
    line_route: Option<usize>,
    ambient_vol: f32,
    ambient_duck: bool,
    ambient_gain: Smooth,
    master_delay: dsp::DelayLine,
    master_delay_samples: Smooth,
    /// Máquinas de efeito (telas RMX 1000 e IGNITE).
    rmx: rmx::Rmx,
}

/// Curva do crossfader. 0: os dois lados cheios no meio; 1: corte rápido nas pontas (scratch);
/// 2: potência constante (mixagem longa).
fn xf_gains(x: f32, curve: u8) -> (f32, f32) {
    match curve {
        1 => {
            let edge = 0.04;
            (((1.0 - x) / edge).min(1.0), (x / edge).min(1.0))
        }
        2 => {
            let a = x * std::f32::consts::FRAC_PI_2;
            (a.cos(), a.sin())
        }
        _ => ((2.0 * (1.0 - x)).min(1.0), (2.0 * x).min(1.0)),
    }
}

/// Botão MASTER. Normal: 0 dB (a música como ela é) no máximo, linear no volume: -6 dB no meio,
/// -12 dB em 1/4. Como no VirtualDJ, o máximo não empurra o som contra o limitador: antes o
/// máximo somava +6 dB e o limitador espremia a música (distorção ao subir o master).
/// `reforco` (CONFIG → ÁUDIO, desligado de fábrica) volta o modo antigo: 0 dB no meio, +6 dB
/// no máximo.
/// Botão do fone (HEADPHONES LEVEL), em curva ao quadrado. Normal: -6 dB no meio, +6 dB no
/// máximo. Reforço (CONFIG → ÁUDIO, ligado de fábrica no Android: o amplificador de fone da REV1
/// é fraco): 0 dB no meio, +12 dB no máximo; o limitador do fone segura os picos.
pub fn fone_gain(v: f32, reforco: bool) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * if reforco { 4.0 } else { 2.0 }
}

pub fn master_gain(v: f32, reforco: bool) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if !reforco {
        v
    } else if v < 0.5 {
        (v / 0.5).powi(2)
    } else {
        1.0 + (v - 0.5) / 0.5 * (dsp::db(6.0) - 1.0)
    }
}

/// Leitura do som do celular. O relógio do celular é outro: a fila fica perto de 200 ms e a
/// leitura anda um pouco mais rápido ou mais devagar (no máximo 0,5%) para não encher nem esvaziar.
struct LineIn {
    rx: rtrb::Consumer<[f32; 2]>,
    primed: bool,
    t: f64,
    prev: [f32; 2],
    cur: [f32; 2],
}

impl LineIn {
    const TARGET: f64 = 9600.0;

    fn new(rx: rtrb::Consumer<[f32; 2]>) -> Self {
        Self { rx, primed: false, t: 0.0, prev: [0.0; 2], cur: [0.0; 2] }
    }

    #[inline]
    fn next(&mut self) -> [f32; 2] {
        let fill = self.rx.slots() as f64;
        if !self.primed {
            if fill < Self::TARGET {
                return [0.0; 2];
            }
            self.primed = true;
        }
        self.t += 1.0 + ((fill - Self::TARGET) / Self::TARGET * 0.002).clamp(-0.005, 0.005);
        while self.t >= 1.0 {
            self.prev = self.cur;
            match self.rx.pop() {
                Ok(f) => self.cur = f,
                Err(_) => {
                    // Esvaziou (celular pausou): silêncio até encher de novo.
                    self.primed = false;
                    self.cur = [0.0; 2];
                }
            }
            self.t -= 1.0;
        }
        let k = self.t as f32;
        [self.prev[0] + (self.cur[0] - self.prev[0]) * k, self.prev[1] + (self.cur[1] - self.prev[1]) * k]
    }
}

impl Engine {
    pub fn new(fs: f64, cmds: rtrb::Consumer<Cmd>, trash: rtrb::Producer<Arc<Track>>, snap: SharedSnap) -> Self {
        Self {
            fs,
            decks: (0..NUM_DECKS).map(|_| Deck::new(fs)).collect(),
            cmds,
            trash,
            snap,
            xf: Smooth::new(0.5, 0.002),
            master: Smooth::new(0.98, 0.002),
            master_v: 0.98,
            master_reforco: false,
            fone_v: 0.6,
            fone_reforco: false,
            fone_limite: 1.0,
            master_fixo: false,
            hp: Smooth::new(0.72, 0.002),
            hp_mix: Smooth::new(0.0, 0.002),
            lim_master: Limiter::new(fs),
            pfl_g: [Smooth::new(0.0, 0.002); NUM_DECKS],
            lim_phones: Limiter::new(fs),
            voices: (0..SAMPLER_SLOTS).map(|_| Voice { track: None, pos: 0.0, playing: false }).collect(),
            pre: [[[0.0; 2]; BLOCK]; NUM_DECKS],
            post: [[[0.0; 2]; BLOCK]; NUM_DECKS],
            master_peak: [0.0; 2],
            fone_pico: 0.0,
            bt: None,
            rec: None,
            bt_source: 1,
            xf_curve: 0,
            xf_side: std::array::from_fn(|d| if d % 2 == 0 { 0 } else { 2 }),
            hp_split: false,
            smart_play: false,
            line_in: None,
            preview: None,
            line_route: Some(3),
            ambient_vol: 0.7,
            ambient_duck: true,
            ambient_gain: Smooth::new(0.0, 0.00006),
            master_delay: dsp::DelayLine::new((fs * 0.6) as usize),
            master_delay_samples: Smooth::new(0.0, 0.0005),
            rmx: rmx::Rmx::new(fs),
        }
    }

    /// Devolve as filas para recriar o motor com outra configuração.
    pub fn into_parts(self) -> (rtrb::Consumer<Cmd>, rtrb::Producer<Arc<Track>>) {
        (self.cmds, self.trash)
    }

    /// Descarta uma música fora da thread de áudio (liberar memória aqui poderia travar o som).
    fn discard(&mut self, t: Arc<Track>) {
        if let Err(rtrb::PushError::Full(t)) = self.trash.push(t) {
            std::mem::forget(t);
        }
    }

    fn commands(&mut self) {
        while let Ok(c) = self.cmds.pop() {
            self.apply(c);
        }
    }

    fn apply(&mut self, c: Cmd) {
        let ok = |d: usize| d < NUM_DECKS;
        match c {
            Cmd::Load { deck, track } if ok(deck) => {
                if let Some(old) = self.decks[deck].load(track) {
                    self.discard(old);
                }
            }
            Cmd::CloneDeck { from, to } if ok(from) && ok(to) && from != to => {
                if let Some(t) = self.decks[from].track.clone() {
                    if let Some(old) = self.decks[to].load(t) {
                        self.discard(old);
                    }
                    let (pos, playing, rate, cue, hotcues) = {
                        let f = &self.decks[from];
                        (f.pos, f.playing, f.rate, f.cue, f.hotcues)
                    };
                    let d = &mut self.decks[to];
                    d.pos = pos;
                    d.playing = playing;
                    d.set_synced_rate(rate);
                    d.cue = cue;
                    d.hotcues = hotcues;
                }
            }
            Cmd::SetPos { deck, pos } if ok(deck) => self.decks[deck].pos = pos.max(0.0),
            Cmd::RestoreCues { deck, cue, hotcues, loop_ } if ok(deck) => self.decks[deck].restore(cue, hotcues, loop_),
            Cmd::PlayToggle(d) if ok(d) => {
                let parado = !self.decks[d].playing;
                self.decks[d].play_toggle();
                self.play_na_batida(d, parado);
            }
            Cmd::Play(d) if ok(d) => {
                let parado = !self.decks[d].playing;
                self.decks[d].play();
                self.play_na_batida(d, parado);
            }
            Cmd::SmartPlay(on) => self.smart_play = on,
            Cmd::KeyShift { deck, semis } if ok(deck) => self.decks[deck].key_shift = semis.clamp(-6.0, 6.0).round(),
            Cmd::Cue { deck, down } if ok(deck) => self.decks[deck].cue_button(down),
            Cmd::GotoCue(d) if ok(d) => self.decks[d].goto_cue(),
            Cmd::CueStop(d) if ok(d) => self.decks[d].cue_stop(),
            Cmd::GotoStart(d) if ok(d) => self.decks[d].pos = 0.0,
            Cmd::Stutter(d) if ok(d) => self.decks[d].stutter(),
            Cmd::Tempo { deck, v } if ok(deck) => self.decks[deck].set_tempo_fader(v),
            Cmd::PitchRangeCycle(d) if ok(d) => self.decks[d].cycle_pitch_range(),
            Cmd::SetPitchRange { deck, range } if ok(deck) => self.decks[deck].set_pitch_range(range),
            Cmd::XfCurve(c) => self.xf_curve = c,
            Cmd::XfAssign { deck, side } if ok(deck) => self.xf_side[deck] = side.min(2),
            Cmd::EqIso(on) => self.decks.iter_mut().for_each(|d| d.set_eq_iso(on)),
            Cmd::FaderCurve(c) => self.decks.iter_mut().for_each(|d| d.set_fader_curve(c)),
            Cmd::HpSplit(on) => self.hp_split = on,
            Cmd::PitchReset(d) if ok(d) => self.decks[d].pitch_reset(),
            Cmd::Sync(d) if ok(d) => self.sync(d),
            Cmd::Vinyl { deck, on } if ok(deck) => self.decks[deck].vinyl = on,
            Cmd::Slip { deck, on } if ok(deck) => self.decks[deck].set_slip(on),
            Cmd::Keylock { deck, on } if ok(deck) => self.decks[deck].keylock = on,
            Cmd::Quantize(on) => self.decks.iter_mut().for_each(|d| d.quantize = on),
            Cmd::Reverse { deck, on } if ok(deck) => self.decks[deck].set_reverse(on),
            Cmd::Brake(d) if ok(d) => self.decks[d].brake(),
            Cmd::JogTouch { deck, down } if ok(deck) => self.decks[deck].jog_touch(down),
            Cmd::JogScratch { deck, ticks } if ok(deck) => self.decks[deck].jog_scratch(ticks),
            Cmd::JogBend { deck, ticks } if ok(deck) => self.decks[deck].jog_bend(ticks),
            Cmd::JogSearch { deck, ticks } if ok(deck) => self.decks[deck].jog_search(ticks),
            Cmd::Hotcue { deck, idx, down } if ok(deck) => self.decks[deck].hotcue(idx, down),
            Cmd::HotcueDelete { deck, idx } if ok(deck) => {
                if let Some(h) = self.decks[deck].hotcues.get_mut(idx) {
                    *h = None;
                }
            }
            Cmd::LoopAuto { deck, beats } if ok(deck) => self.decks[deck].loop_auto(beats),
            Cmd::LoopToggle(d) if ok(d) => self.decks[d].loop_toggle(),
            Cmd::LoopHalve(d) if ok(d) => self.decks[d].loop_resize(0.5),
            Cmd::LoopDouble(d) if ok(d) => self.decks[d].loop_resize(2.0),
            Cmd::LoopIn(d) if ok(d) => self.decks[d].loop_in_point(),
            Cmd::LoopOut(d) if ok(d) => self.decks[d].loop_out_point(),
            Cmd::ReloopExit(d) if ok(d) => self.decks[d].reloop_exit(),
            Cmd::BeatJump { deck, beats } if ok(deck) => self.decks[deck].beat_jump(beats),
            Cmd::Roll { deck, beats, down } if ok(deck) => self.decks[deck].roll(beats, down),
            Cmd::Trans { deck, beats, down } if ok(deck) => self.decks[deck].trans(beats, down),
            Cmd::TrackingPad { deck, semis } if ok(deck) => self.decks[deck].tracking_pad(semis),
            Cmd::Trim { deck, v } if ok(deck) => self.decks[deck].set_trim(v),
            Cmd::AutoGain(on) => self.decks.iter_mut().for_each(|d| d.set_auto_gain(on)),
            Cmd::Eq { deck, band, v } if ok(deck) => self.decks[deck].set_eq(band, v),
            Cmd::Filter { deck, v } if ok(deck) => self.decks[deck].filter_v = v.clamp(0.0, 1.0),
            Cmd::Fader { deck, v } if ok(deck) => self.decks[deck].set_fader(v),
            Cmd::Pfl { deck, on } if ok(deck) => self.decks[deck].pfl = on,
            Cmd::Crossfader(v) => self.xf.set(v.clamp(0.0, 1.0)),
            Cmd::MasterLevel(v) => {
                self.master_v = v;
                self.atualiza_master();
            }
            Cmd::MasterBoost(on) => {
                self.master_reforco = on;
                self.atualiza_master();
            }
            Cmd::MasterFixo(on) => {
                self.master_fixo = on;
                self.atualiza_master();
            }
            Cmd::HeadphoneLevel(v) => {
                self.fone_v = v;
                MEDIDOR_FONE_BOTAO.store(v.to_bits(), Relaxed);
                self.hp.set(fone_gain(v * self.fone_limite, self.fone_reforco));
            }
            Cmd::FoneReforco(on) => {
                self.fone_reforco = on;
                self.hp.set(fone_gain(self.fone_v * self.fone_limite, on));
            }
            Cmd::FoneLimite(l) => {
                self.fone_limite = l.clamp(0.5, 1.0);
                self.hp.set(fone_gain(self.fone_v * self.fone_limite, self.fone_reforco));
            }
            Cmd::HeadphoneMix(v) => self.hp_mix.set(v.clamp(0.0, 1.0)),
            Cmd::FxKind { deck, slot, kind } if ok(deck) => {
                if let Some(f) = self.decks[deck].fx.get_mut(slot) {
                    f.set_kind(kind);
                }
            }
            Cmd::FxActive { deck, slot, on } if ok(deck) => {
                if let Some(f) = self.decks[deck].fx.get_mut(slot) {
                    f.set_active(on);
                }
            }
            Cmd::FxLevel { deck, slot, v } if ok(deck) => {
                if let Some(f) = self.decks[deck].fx.get_mut(slot) {
                    f.set_level(v);
                }
            }
            Cmd::FxBeats { deck, slot, beats } if ok(deck) => {
                if let Some(f) = self.decks[deck].fx.get_mut(slot) {
                    f.beats = beats;
                }
            }
            Cmd::SamplerPlay { slot, track } if slot < SAMPLER_SLOTS => {
                let v = &mut self.voices[slot];
                v.pos = 0.0;
                v.playing = true;
                if let Some(old) = v.track.replace(track) {
                    self.discard(old);
                }
            }
            Cmd::SamplerStop(s) if s < SAMPLER_SLOTS => self.voices[s].playing = false,
            Cmd::BtAttach(p) => self.bt = Some(p),
            Cmd::BtDetach => self.bt = None,
            Cmd::RecAttach(p) => self.rec = Some(p),
            Cmd::RecDetach => self.rec = None,
            Cmd::BtSource(s) => self.bt_source = s,
            Cmd::AmbientVolume(v) => self.ambient_vol = v.clamp(0.0, 1.0),
            Cmd::AmbientDuck(on) => self.ambient_duck = on,
            Cmd::LineInAttach(c) => self.line_in = Some(LineIn::new(c)),
            Cmd::LineInDetach => self.line_in = None,
            Cmd::PreviewAttach(c) => self.preview = Some(c),
            Cmd::PreviewDetach => self.preview = None,
            Cmd::LineInRoute(r) => self.line_route = r.filter(|&d| d < NUM_DECKS),
            Cmd::MasterDelay(ms) => self.master_delay_samples.set((ms.clamp(0.0, 500.0) / 1000.0) * self.fs as f32),
            Cmd::Rmx(p) => self.rmx.set(p),
            Cmd::RmxPad { maq, som } => self.rmx.pad(maq, som),
            Cmd::RmxApagar { maq, som } => self.rmx.apagar(maq, som),
            Cmd::RmxSom { maq, som, track } => {
                if let Some(old) = self.rmx.som(maq, som, track) {
                    self.discard(old);
                }
            }
            other => {
                // Índice inválido: só descarta (sem alocação; a música vai para a lixeira).
                if let Cmd::Load { track, .. } | Cmd::SamplerPlay { track, .. } = other {
                    self.discard(track);
                }
            }
        }
    }

    /// Escolhe o deck de referência para o sync: outro deck tocando, o mais alto no fader.
    /// Ganho do master a partir do botão, do reforço e do modo "MASTER só na controladora"
    /// (nesse modo o botão é ignorado aqui: vale a posição de máximo).
    fn atualiza_master(&mut self) {
        let v = if self.master_fixo { 1.0 } else { self.master_v };
        self.master.set(master_gain(v, self.master_reforco));
    }

    fn sync_master(&self, d: usize) -> Option<usize> {
        let usable = |i: usize| i != d && self.decks[i].has_bpm();
        let pick = |playing_only: bool| {
            (0..NUM_DECKS)
                .filter(|&i| usable(i) && (!playing_only || self.decks[i].playing))
                .max_by(|&a, &b| self.decks[a].fader_v.total_cmp(&self.decks[b].fader_v))
        };
        pick(true).or_else(|| pick(false))
    }

    fn sync(&mut self, d: usize) {
        if !self.decks[d].has_bpm() {
            return;
        }
        let Some(m) = self.sync_master(d) else { return };
        let mb = self.decks[m].bpm_eff();
        let tb = self.decks[d].track.as_ref().map_or(0.0, |t| t.bpm());
        if mb <= 0.0 || tb <= 0.0 {
            return;
        }
        // Aceita meia/dupla velocidade, escolhendo a razão mais perto de 1.
        let r = [mb / tb, mb * 2.0 / tb, mb / 2.0 / tb]
            .into_iter()
            .min_by(|a, b| (a - 1.0).abs().total_cmp(&(b - 1.0).abs()))
            .unwrap_or(1.0);
        let key = 2f64.powf(self.decks[d].key_semis / 12.0);
        self.decks[d].set_synced_rate(r / key);
        self.align_phase(d, m);
    }

    /// Play na batida: o deck acabou de começar a tocar e outro deck está tocando: a música
    /// entra na fase dele (anda no máximo meia batida). O andamento continua com o DJ (ou SYNC).
    fn play_na_batida(&mut self, d: usize, estava_parado: bool) {
        if !self.smart_play || !estava_parado || !self.decks[d].playing || !self.decks[d].has_bpm() || self.decks[d].na_mao() {
            return;
        }
        if let Some(m) = self.sync_master(d).filter(|&m| self.decks[m].playing) {
            // Só quando os dois andam no mesmo tempo (até 8%, ou metade/dobro): com BPMs
            // diferentes não existe "a batida do outro" para entrar.
            let (a, b) = (self.decks[d].bpm_eff(), self.decks[m].bpm_eff());
            if b > 0.0 && [1.0, 2.0, 0.5].iter().any(|k| (a * k / b - 1.0).abs() < 0.08) {
                self.align_phase(d, m);
            }
        }
    }

    /// Põe o deck `d` na mesma fase da batida do deck `m`.
    fn align_phase(&mut self, d: usize, m: usize) {
        let pm = self.decks[m].beats_at(self.decks[m].pos).rem_euclid(1.0);
        let pd = self.decks[d].beats_at(self.decks[d].pos).rem_euclid(1.0);
        let mut diff = pm - pd;
        if diff > 0.5 {
            diff -= 1.0;
        } else if diff < -0.5 {
            diff += 1.0;
        }
        let bl = self.decks[d].beat_len();
        let deck = &mut self.decks[d];
        deck.pos = (deck.pos + diff * bl).max(0.0);
    }

    fn sync_ok(&self, d: usize) -> bool {
        let deck = &self.decks[d];
        if !deck.has_bpm() || !deck.playing {
            return false;
        }
        let Some(m) = self.sync_master(d) else { return false };
        let (a, b) = (deck.bpm_eff(), self.decks[m].bpm_eff());
        let bpm_ok = [b, b * 2.0, b / 2.0].iter().any(|x| (a - x).abs() < 0.05);
        let pm = self.decks[m].beats_at(self.decks[m].pos).rem_euclid(1.0);
        let pd = deck.beats_at(deck.pos).rem_euclid(1.0);
        let diff = (pm - pd).abs();
        bpm_ok && diff.min(1.0 - diff) < 0.04
    }

    pub fn process(&mut self, out: &mut [f32], channels: usize) {
        sem_denormais();
        self.commands();
        let frames = out.len() / channels.max(1);
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(BLOCK);
            // Som do celular: lido uma vez por bloco; vai para um deck ou para o master.
            let mut live = [[0.0f32; 2]; BLOCK];
            let live_deck = match self.line_in.as_mut() {
                Some(li) => {
                    live[..n].iter_mut().for_each(|f| *f = li.next());
                    self.line_route
                }
                None => None,
            };
            // Pré-escuta: lida uma vez por bloco; faltou (o leitor atrasou), silêncio.
            let mut pv = [[0.0f32; 2]; BLOCK];
            let tem_pv = match self.preview.as_mut() {
                Some(rx) => {
                    pv[..n].iter_mut().for_each(|f| *f = rx.pop().unwrap_or([0.0; 2]));
                    true
                }
                None => false,
            };
            let grade = self.grade();
            let beat_len = self.live_beat_len();
            for d in 0..NUM_DECKS {
                let (pre, post) = (&mut self.pre[d][..n], &mut self.post[d][..n]);
                if Some(d) == live_deck {
                    self.decks[d].render_live(&live[..n], pre, post, beat_len);
                } else {
                    self.decks[d].render(pre, post);
                }
            }
            let live_master = self.line_in.is_some() && live_deck.is_none();
            // Som ambiente abaixa sozinho (em ~1 s) quando algum deck está tocando com o fader aberto.
            let dj_playing = self.decks.iter().any(|d| d.playing && d.fader_v > 0.05);
            let sp_target = if self.ambient_duck && dj_playing { 0.0 } else { self.ambient_vol };
            let any_cue = self.decks.iter().any(|d| d.pfl);
            for d in 0..NUM_DECKS {
                self.pfl_g[d].set(if self.decks[d].pfl { 1.0 } else { 0.0 });
            }
            self.ambient_gain.set(sp_target);
            // Soma dos decks: `fx` passa pelas máquinas de efeito, `fora` vai direto ao master (os
            // decks que não são o alvo); `cue` vai para o fone.
            // Máquinas dormindo (sem uso): tudo direto, sem a conta da divisão.
            let dorme = self.rmx.dorme();
            let geral = dorme || self.rmx.alvo_master();
            let mut fx = [[0.0f32; 2]; BLOCK];
            let mut fora = [[0.0f32; 2]; BLOCK];
            let mut cue = [[0.0f32; 2]; BLOCK];
            for i in 0..n {
                let (ga, gb) = xf_gains(self.xf.next(), self.xf_curve);
                let mut m = [0.0f32; 2];
                let mut o = [0.0f32; 2];
                let mut c = [0.0f32; 2];
                for d in 0..NUM_DECKS {
                    let g = match self.xf_side[d] {
                        0 => ga,
                        2 => gb,
                        _ => 1.0,
                    };
                    let p = self.post[d][i];
                    if dorme {
                        m[0] += p[0] * g;
                        m[1] += p[1] * g;
                    } else {
                        let e = self.rmx.envio[d].next();
                        m[0] += p[0] * g * e;
                        m[1] += p[1] * g * e;
                        o[0] += p[0] * g * (1.0 - e);
                        o[1] += p[1] * g * (1.0 - e);
                    }
                    let pg = self.pfl_g[d].next();
                    if pg > 1e-5 {
                        let q = self.pre[d][i];
                        c[0] += q[0] * pg;
                        c[1] += q[1] * pg;
                    }
                }
                let s = if geral { &mut m } else { &mut o };
                for v in self.voices.iter_mut() {
                    if !v.playing {
                        continue;
                    }
                    if let Some(t) = &v.track {
                        let (l, r) = t.sample(v.pos);
                        s[0] += l * 0.8;
                        s[1] += r * 0.8;
                        v.pos += t.sr / self.fs;
                        if v.pos >= t.frames as f64 {
                            v.playing = false;
                        }
                    }
                }
                let sg = self.ambient_gain.next();
                // Celular no master: som ambiente, com volume próprio e "abaixar quando um deck toca".
                if live_master {
                    s[0] += live[i][0] * sg;
                    s[1] += live[i][1] * sg;
                }
                fx[i] = m;
                fora[i] = o;
                cue[i] = c;
            }
            self.rmx.process(&mut fx[..n], grade);
            for i in 0..n {
                let m = [fx[i][0] + fora[i][0], fx[i][1] + fora[i][1]];
                let c = cue[i];
                let mg = self.master.next();
                // Limitador (picos abaixo de -1 dBFS) e, por segurança, o soft clip.
                let l = self.lim_master.process([m[0] * mg, m[1] * mg]);
                let mo = [soft_clip(l[0]), soft_clip(l[1])];
                let mix = self.hp_mix.next();
                let hg = self.hp.next();
                let mut hin = if self.hp_split {
                    // Mono dividido: cue no ouvido esquerdo (sem CUE ligado, o master), master no direito.
                    let mm = (mo[0] + mo[1]) * 0.5;
                    [if any_cue || tem_pv { (c[0] + c[1]) * 0.5 } else { mm }, mm]
                } else {
                    [c[0] * (1.0 - mix) + mo[0] * mix, c[1] * (1.0 - mix) + mo[1] * mix]
                };
                // Pré-escuta: entra no fone sem passar pelo knob CUE/MASTER (sempre dá para ouvir;
                // o volume do fone controla). No fone dividido, no ouvido do cue.
                if tem_pv {
                    let q = pv[i];
                    if self.hp_split {
                        hin[0] += (q[0] + q[1]) * 0.5 * 0.8;
                    } else {
                        hin[0] += q[0] * 0.8;
                        hin[1] += q[1] * 0.8;
                    }
                }
                let hl = self.lim_phones.process([hin[0] * hg, hin[1] * hg]);
                let h = [soft_clip(hl[0]), soft_clip(hl[1])];
                // Bluetooth: master (sem o atraso) ou fone; se a fila encher, o quadro é descartado.
                // Gravação do set: o master como sai (sem o atraso do Bluetooth).
                if let Some(p) = self.rec.as_mut() {
                    let _ = p.push(mo);
                }
                if let Some(p) = self.bt.as_mut() {
                    let _ = p.push(if self.bt_source == 2 { h } else { mo });
                }
                // Atraso do master com fio para alinhar com a caixa Bluetooth.
                let dly = self.master_delay_samples.next();
                self.master_delay.write(mo);
                let mw = if dly >= 1.0 { self.master_delay.read(dly) } else { mo };
                let base = (done + i) * channels;
                let frame = &mut out[base..base + channels];
                frame.iter_mut().for_each(|s| *s = 0.0);
                frame[0] = mw[0];
                if channels > 1 {
                    frame[1] = mw[1];
                }
                if channels >= 4 {
                    frame[2] = h[0];
                    frame[3] = h[1];
                }
                self.fone_pico = self.fone_pico.max(h[0].abs()).max(h[1].abs());
                self.master_peak[0] = self.master_peak[0].max(mo[0].abs());
                self.master_peak[1] = self.master_peak[1].max(mo[1].abs());
            }
            done += n;
        }
        self.publish();
    }

    /// Batida para os efeitos no deck do celular: a da música que está tocando (ou 120 BPM).
    fn live_beat_len(&self) -> f32 {
        let bpm = self.decks.iter().find(|d| d.playing && d.has_bpm()).map_or(120.0, |d| d.bpm_eff());
        (self.fs * 60.0 / bpm.clamp(40.0, 250.0)) as f32
    }

    /// Quem manda no ritmo das máquinas de efeito: o deck tocando mais alto no fader (posição em
    /// batidas e BPM).
    fn grade(&self) -> Option<(f64, f64)> {
        self.decks
            .iter()
            .filter(|d| d.playing && d.has_bpm() && d.bpm_eff() > 0.0)
            .max_by(|a, b| a.fader_v.total_cmp(&b.fader_v))
            .map(|d| (d.beats_at(d.pos), d.bpm_eff()))
    }

    fn publish(&mut self) {
        medir(&MEDIDOR_FONE_PICO, self.fone_pico);
        medir(&MEDIDOR_MASTER_PICO, self.master_peak[0].max(self.master_peak[1]));
        self.fone_pico = 0.0;
        if let Some(mut s) = self.snap.try_lock() {
            let mut snap = Snapshot {
                decks: std::array::from_fn(|d| self.decks[d].snapshot()),
                master_peak: self.master_peak,
                master_limit: self.lim_master.min_gain,
                sampler_playing: std::array::from_fn(|i| self.voices[i].playing),
                rmx: self.rmx.retrato(),
                sample_rate: self.fs,
            };
            let (ga, gb) = xf_gains(self.xf.cur, self.xf_curve);
            for d in 0..NUM_DECKS {
                let xf = match self.xf_side[d] {
                    0 => ga,
                    2 => gb,
                    _ => 1.0,
                };
                let s = &mut snap.decks[d];
                s.no_ar = s.loaded && s.playing && s.fader > 0.1 && xf > 0.05;
                snap.decks[d].sync_ok = self.sync_ok(d);
                snap.decks[d].live = self.line_in.is_some() && self.line_route == Some(d);
            }
            *s = snap;
            self.master_peak = [0.0; 2];
            self.lim_master.min_gain = 1.0;
        }
    }
}

/// Liga no processador o modo que zera números minúsculos ("denormais", FTZ + DAZ) na thread que
/// chamou. Quando um filtro, o EQ ou a cauda de um efeito vai morrendo até o silêncio (deck parado,
/// fim da música), os números ficam tão pequenos que um processador antigo faz a conta até 100
/// vezes mais devagar: o som atrasa e "poca" depois de um tempo tocando. Zerar não muda nada que dê
/// para ouvir (fica abaixo de -700 dB). Custa duas instruções por bloco.
#[inline]
pub fn sem_denormais() {
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    unsafe {
        use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        let csr = _mm_getcsr();
        if csr & 0x8040 != 0x8040 {
            _mm_setcsr(csr | 0x8040);
        }
    }
}
