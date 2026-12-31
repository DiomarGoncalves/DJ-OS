//! Testes do motor de áudio (rodar com `cargo test`).

use super::deck::Deck;
use super::fx::{beats_label, step_beats, FxCtx, FxKind, FxSlot, BEATS};
use super::dsp::Limiter;
use super::Engine;
use crate::shared::{Cmd, Snapshot};
use crate::track::{synthetic, Track};
use parking_lot::Mutex;
use std::sync::Arc;

const FS: f64 = 48000.0;

fn track(bpm: f64) -> Arc<Track> {
    Arc::new(synthetic(30.0, FS, bpm, 0.25))
}

fn deck_with(bpm: f64) -> Deck {
    let mut d = Deck::new(FS);
    d.load(track(bpm));
    d
}

/// Ligar o keylock tocando (pitch fora do zero) não abre buraco no som: antes o keylock
/// recomeçava do silêncio e o volume caía a zero e subia em ~21 ms.
#[test]
fn keylock_liga_sem_buraco() {
    let mut d = tone_deck(false);
    render(&mut d, 24000);
    d.keylock = true;
    let out = render(&mut d, 4800);
    // Volume (pico) em janelas de 5 ms (> 1 ciclo de 220 Hz): nenhuma pode cair muito.
    let menor = out.chunks(240).map(|w| w.iter().fold(0.0f32, |a, s| a.max(s[0].abs()))).fold(f32::MAX, f32::min);
    assert!(menor > 0.3 * 0.7, "volume caiu para {menor:.3} (normal 0,3) ao ligar o keylock");
}

/// Toca `frames` frames no deck e devolve o último bloco renderizado (pós-fader).
fn render(d: &mut Deck, frames: usize) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(frames);
    let (mut pre, mut post) = ([[0.0f32; 2]; 64], [[0.0f32; 2]; 64]);
    let mut left = frames;
    while left > 0 {
        let n = left.min(64);
        d.render(&mut pre[..n], &mut post[..n]);
        out.extend_from_slice(&post[..n]);
        left -= n;
    }
    out
}

// ------------------------------------------------------------------ transporte

#[test]
fn carrega_no_primeiro_tempo_e_parado() {
    let d = deck_with(128.0);
    assert!(!d.playing);
    assert!((d.cue - 0.25 * FS).abs() < 1.0, "cue deve começar na primeira batida");
    assert!(d.at_cue());
}

#[test]
fn cue_estilo_cdj() {
    let mut d = deck_with(128.0);
    // Parado no cue: segurar CUE toca, soltar volta ao cue parado.
    d.cue_button(true);
    assert!(d.playing && d.cue_preview);
    render(&mut d, 4800);
    assert!(d.pos > d.cue);
    d.cue_button(false);
    assert!(!d.playing);
    assert_eq!(d.pos, d.cue);

    // Tocando: CUE volta ao cue e para.
    d.play_toggle();
    render(&mut d, 9600);
    d.cue_button(true);
    assert!(!d.playing);
    assert_eq!(d.pos, d.cue);
    d.cue_button(false);

    // Parado fora do cue: CUE marca um cue novo ali (sem QUANTIZE, exatamente ali).
    d.quantize = false;
    d.pos = 5.0 * FS;
    d.cue_button(true);
    assert_eq!(d.cue, 5.0 * FS);
    assert!(!d.playing);
}

#[test]
fn play_durante_preview_continua_tocando() {
    let mut d = deck_with(128.0);
    d.cue_button(true);
    d.play_toggle();
    d.cue_button(false);
    assert!(d.playing, "CUE segurado + PLAY deve continuar tocando ao soltar o CUE");
}

#[test]
fn hotcue_marca_pula_e_preview() {
    let mut d = deck_with(128.0);
    d.quantize = false; // posição livre (o QUANTIZE tem teste próprio)
    d.pos = 3.0 * FS;
    d.hotcue(0, true);
    d.hotcue(0, false);
    assert_eq!(d.hotcues[0], Some(3.0 * FS));

    // Parado: segurar o hotcue toca dali, soltar volta e para.
    d.pos = 10.0 * FS;
    d.hotcue(0, true);
    assert!(d.playing);
    render(&mut d, 4800);
    d.hotcue(0, false);
    assert!(!d.playing);
    assert_eq!(d.pos, 3.0 * FS);

    // Tocando: só pula.
    d.play_toggle();
    d.pos = 12.0 * FS;
    d.hotcue(0, true);
    d.hotcue(0, false);
    assert!(d.playing);
}

#[test]
fn para_no_fim_da_musica() {
    let mut d = deck_with(128.0);
    d.pos = 29.99 * FS;
    d.play_toggle();
    render(&mut d, 4800);
    assert!(!d.playing);
}

#[test]
fn pitch_e_faixa() {
    let mut d = deck_with(128.0);
    d.set_tempo_fader(1.0);
    assert!((d.rate - 1.08).abs() < 1e-9);
    d.cycle_pitch_range();
    // Depois de trocar a faixa o fader só volta a valer ao passar pelo valor atual.
    d.set_tempo_fader(1.0);
    assert!((d.rate - 1.08).abs() < 1e-9);
    d.set_tempo_fader(0.75); // 1 + 0.16 * 0.5 = 1.08: pega o fader
    d.set_tempo_fader(1.0);
    assert!((d.rate - 1.16).abs() < 1e-9);
}

// ------------------------------------------------------------------- loops

#[test]
fn autoloop_fica_dentro_do_loop() {
    let mut d = deck_with(120.0);
    d.pos = 2.3 * FS;
    d.play_toggle();
    d.loop_auto(4.0);
    let (a, b) = (d.loop_in.unwrap(), d.loop_out.unwrap());
    assert!((b - a - 4.0 * d.beat_len()).abs() < 1.0, "loop de 4 batidas");
    // A entrada do loop cai numa batida da grade.
    let beats = d.beats_at(a);
    assert!((beats - beats.round()).abs() < 1e-6);
    for _ in 0..20 {
        render(&mut d, 4800);
        assert!(d.pos >= a - 1.0 && d.pos < b + 1.0, "posição {} fora do loop [{a}, {b})", d.pos);
    }
    // Mesmo tamanho de novo: desliga.
    d.loop_auto(4.0);
    assert!(!d.loop_on);
}

#[test]
fn loop_metade_dobro_e_reloop() {
    let mut d = deck_with(120.0);
    d.pos = 5.0 * FS;
    d.loop_toggle();
    assert!(d.loop_on && d.loop_beats == 4.0);
    d.loop_resize(0.5);
    assert_eq!(d.loop_beats, 2.0);
    assert!((d.loop_out.unwrap() - d.loop_in.unwrap() - 2.0 * d.beat_len()).abs() < 1.0);
    d.loop_resize(2.0);
    d.loop_resize(2.0);
    assert_eq!(d.loop_beats, 8.0);
    d.reloop_exit();
    assert!(!d.loop_on);
    d.pos = 20.0 * FS;
    d.reloop_exit();
    assert!(d.loop_on);
    assert_eq!(d.pos, d.loop_in.unwrap());
}

#[test]
fn loop_in_out_manual() {
    let mut d = deck_with(120.0);
    d.quantize = false; // posição livre (o QUANTIZE tem teste próprio)
    d.pos = 4.0 * FS;
    d.loop_in_point();
    d.pos = 6.0 * FS;
    d.loop_out_point();
    assert!(d.loop_on);
    assert_eq!(d.loop_in, Some(4.0 * FS));
    assert_eq!(d.loop_out, Some(6.0 * FS));
}

#[test]
fn roll_volta_onde_estaria() {
    let mut d = deck_with(120.0);
    d.pos = 3.0 * FS;
    d.play_toggle();
    let start = d.pos;
    d.roll(0.25, true);
    let frames = 48000;
    render(&mut d, frames);
    // Durante o roll a posição fica presa num pedaço de 1/4 de batida.
    d.roll(0.25, false);
    let expected = start + frames as f64;
    assert!((d.pos - expected).abs() < 2.0, "depois do roll deve estar em {expected}, está em {}", d.pos);
}

#[test]
fn beat_jump_anda_batidas() {
    let mut d = deck_with(120.0);
    d.pos = 10.0 * FS;
    d.beat_jump(4.0);
    assert!((d.pos - (10.0 * FS + 4.0 * d.beat_len())).abs() < 1e-6);
    d.beat_jump(-8.0);
    assert!((d.pos - (10.0 * FS - 4.0 * d.beat_len())).abs() < 1e-6);
    d.pos = 0.1 * FS;
    d.beat_jump(-8.0);
    assert_eq!(d.pos, 0.0, "não passa do começo");
}

// --------------------------------------------------------------- mixer do deck

#[test]
fn eq_e_filtro_no_centro_nao_mudam_o_som() {
    let mut d = deck_with(128.0);
    let t = d.track.clone().unwrap();
    d.pos = 1.0 * FS;
    d.play_toggle();
    let start = d.pos;
    let out = render(&mut d, 9600);
    // Depois que os filtros assentam, a saída é igual à música.
    for (i, s) in out.iter().enumerate().skip(4800) {
        let (l, _) = t.sample(start + i as f64);
        assert!((s[0] - l).abs() < 1e-3, "frame {i}: {} vs {l}", s[0]);
    }
}

#[test]
fn eq_no_minimo_corta() {
    let mut d = deck_with(128.0);
    for b in 0..3 {
        d.set_eq(b, 0.0);
    }
    d.play_toggle();
    let out = render(&mut d, 48000);
    let peak = out[24000..].iter().fold(0.0f32, |a, s| a.max(s[0].abs()));
    assert!(peak < 0.01, "com os 3 EQs no mínimo sobrou {peak}");
}

#[test]
fn modo_eq_corta_tudo_ou_ate_26_db() {
    use super::deck::eq_gain;
    assert_eq!(eq_gain(0.0, true), 0.0);
    let g = 20.0 * eq_gain(0.0, false).log10();
    assert!((g + 26.0).abs() < 0.1, "EQ no mínimo: {g} dB");
    for iso in [true, false] {
        assert!((eq_gain(0.5, iso) - 1.0).abs() < 1e-6, "centro em 0 dB");
    }
    // Trocar o modo com o EQ já no mínimo vale na hora.
    let mut d = deck_with(128.0);
    for b in 0..3 {
        d.set_eq(b, 0.0);
    }
    d.set_eq_iso(false);
    d.play_toggle();
    let out = render(&mut d, 48000);
    let peak = out[24000..].iter().fold(0.0f32, |a, s| a.max(s[0].abs()));
    assert!(peak > 0.005, "modo EQ: o som baixa, mas não some ({peak})");
}

#[test]
fn curvas_do_fader_de_canal() {
    use super::deck::fader_gain;
    for c in 0..3 {
        assert_eq!(fader_gain(0.0, c), 0.0);
        assert_eq!(fader_gain(1.0, c), 1.0);
    }
    assert!(fader_gain(0.5, 0) < fader_gain(0.5, 1) && fader_gain(0.5, 1) < fader_gain(0.5, 2));
}

#[test]
fn fader_no_zero_cala() {
    let mut d = deck_with(128.0);
    d.set_fader(0.0);
    d.play_toggle();
    let out = render(&mut d, 24000);
    assert!(out[12000..].iter().all(|s| s[0].abs() < 1e-4));
}

// ------------------------------------------------------------------- efeitos

fn noise(n: usize, seed: &mut u32) -> Vec<[f32; 2]> {
    (0..n)
        .map(|_| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            let v = (*seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
            [v * 0.5, v * 0.5]
        })
        .collect()
}

#[test]
fn efeitos_nao_estouram() {
    let mut seed = 99u32;
    let so: Option<String> = std::env::var("DJOS_SO").ok();
    for kind in FxKind::ALL {
        if so.as_ref().is_some_and(|x| *x != format!("{kind:?}")) {
            continue;
        }
        for &beats in &BEATS {
            let mut f = FxSlot::new(kind, FS as f32);
            f.beats = beats;
            f.set_level(1.0);
            f.set_active(true);
            let mut ctx = FxCtx { beat_len: (FS * 60.0 / 128.0) as f32, beat_pos: 0.0 };
            for (i, x) in noise(96000, &mut seed).into_iter().enumerate() {
                ctx.beat_pos = i as f64 / ctx.beat_len as f64;
                let y = f.process(x, &ctx);
                assert!(y[0].is_finite() && y[1].is_finite(), "{kind:?} {beats}: NaN/inf");
                assert!(y[0].abs() < 8.0 && y[1].abs() < 8.0, "{kind:?} {beats}: estourou ({})", y[0]);
            }
        }
    }
}

#[test]
fn cauda_continua_e_depois_some() {
    let mut seed = 7u32;
    for kind in [FxKind::Echo, FxKind::PingPong, FxKind::Reverb] {
        let mut f = FxSlot::new(kind, FS as f32);
        f.set_level(0.8);
        f.set_active(true);
        let ctx = FxCtx { beat_len: (FS * 60.0 / 128.0) as f32, beat_pos: 0.0 };
        for x in noise(48000, &mut seed) {
            f.process(x, &ctx);
        }
        f.set_active(false);
        // Logo depois de desligar ainda sai som (a cauda), mesmo sem entrada.
        let mut early = 0.0f32;
        for _ in 0..9600 {
            early = early.max(f.process([0.0, 0.0], &ctx)[0].abs());
        }
        assert!(early > 1e-3, "{kind:?}: a cauda sumiu na hora");
        // Depois de bastante tempo, some e o efeito para de processar.
        for _ in 0..(48000 * 20) {
            f.process([0.0, 0.0], &ctx);
        }
        let late = f.process([0.0, 0.0], &ctx)[0].abs();
        assert!(late < 1e-4, "{kind:?}: a cauda não sumiu ({late})");
        assert!(!f.sounding(), "{kind:?}: continua marcado como soando");
    }
}

#[test]
fn efeito_desligado_sem_cauda_passa_direto() {
    let mut seed = 3u32;
    for kind in [FxKind::Flanger, FxKind::Phaser, FxKind::Wahwah, FxKind::Noise, FxKind::Cut, FxKind::Roll, FxKind::Crush, FxKind::Brake, FxKind::Backspin] {
        let mut f = FxSlot::new(kind, FS as f32);
        f.set_level(1.0);
        let ctx = FxCtx { beat_len: 22500.0, beat_pos: 0.0 };
        for x in noise(1000, &mut seed) {
            assert_eq!(f.process(x, &ctx), x, "{kind:?} desligado mexeu no som");
        }
    }
}

// --------------------------------------------------------------- motor inteiro

struct Rig {
    engine: Engine,
    tx: rtrb::Producer<Cmd>,
    snap: Arc<Mutex<Snapshot>>,
}

fn rig() -> Rig {
    let (tx, rx) = rtrb::RingBuffer::new(1024);
    let (trash_tx, _trash_rx) = rtrb::RingBuffer::new(64);
    let snap = Arc::new(Mutex::new(Snapshot::default()));
    Rig { engine: Engine::new(FS, rx, trash_tx, snap.clone()), tx, snap }
}

impl Rig {
    fn send(&mut self, c: Cmd) {
        assert!(self.tx.push(c).is_ok());
    }

    /// Roda o motor com 4 canais e devolve o pico de cada canal.
    fn run(&mut self, frames: usize) -> [f32; 4] {
        let mut buf = vec![0.0f32; 512 * 4];
        let mut peak = [0.0f32; 4];
        for _ in 0..frames / 512 {
            self.engine.process(&mut buf, 4);
            for f in buf.chunks_exact(4) {
                for c in 0..4 {
                    peak[c] = peak[c].max(f[c].abs());
                }
            }
        }
        peak
    }
}

#[test]
fn crossfader_corta_o_lado_oposto() {
    let mut r = rig();
    r.send(Cmd::Load { deck: 1, track: track(128.0) });
    r.send(Cmd::PlayToggle(1));
    r.send(Cmd::Crossfader(0.0));
    r.run(48000);
    let p = r.run(24000);
    assert!(p[0] < 1e-3, "crossfader todo à esquerda deveria calar o deck 2 (sobrou {})", p[0]);
    r.send(Cmd::Crossfader(1.0));
    r.run(24000);
    let p = r.run(24000);
    assert!(p[0] > 0.1, "crossfader à direita deveria tocar o deck 2");
}

#[test]
fn master_no_maximo_e_0_db() {
    use super::master_gain;
    let db = |g: f32| 20.0 * g.log10();
    // Normal: máximo = 0 dB (não empurra a música contra o limitador), meio -6 dB.
    assert_eq!(master_gain(0.0, false), 0.0);
    assert!((master_gain(1.0, false) - 1.0).abs() < 1e-6);
    assert!((db(master_gain(0.5, false)) + 6.0).abs() < 0.1);
    assert!((db(master_gain(0.25, false)) + 12.0).abs() < 0.1);
    // Reforço (modo antigo): 0 dB no meio, +6 dB no máximo.
    assert_eq!(master_gain(0.0, true), 0.0);
    assert!((master_gain(0.5, true) - 1.0).abs() < 1e-6);
    assert!((db(master_gain(1.0, true)) - 6.0).abs() < 0.1);
    assert!((db(master_gain(0.25, true)) + 12.0).abs() < 0.1);
}

#[test]
fn master_so_na_controladora_ignora_o_botao() {
    // Como no VirtualDJ com a REV1: o botão MASTER age dentro da controladora, o programa manda
    // o som cheio. Desligando o modo, volta a valer a posição do botão.
    let mut r = rig();
    r.send(Cmd::Load { deck: 0, track: track(128.0) });
    r.send(Cmd::PlayToggle(0));
    r.send(Cmd::MasterLevel(1.0));
    r.run(48000);
    let cheio = r.run(24000)[0];
    r.send(Cmd::MasterLevel(0.0));
    r.run(24000);
    assert!(r.run(24000)[0] < 1e-4, "modo normal: MASTER no zero cala");
    r.send(Cmd::MasterFixo(true));
    r.run(24000);
    let p = r.run(24000)[0];
    assert!((p - cheio).abs() < 0.02 * cheio, "só na controladora: som cheio com o botão no zero ({p} x {cheio})");
    r.send(Cmd::MasterFixo(false));
    r.run(24000);
    assert!(r.run(24000)[0] < 1e-4, "desligando o modo volta a posição do botão");
}

#[test]
fn deck_fora_do_crossfader_ignora_o_crossfader() {
    let mut r = rig();
    r.send(Cmd::Load { deck: 1, track: track(128.0) });
    r.send(Cmd::PlayToggle(1));
    r.send(Cmd::Crossfader(0.0));
    r.send(Cmd::XfAssign { deck: 1, side: 1 });
    r.run(48000);
    let p = r.run(24000);
    assert!(p[0] > 0.1, "THRU: o deck 2 toca com o crossfader todo à esquerda");
    r.send(Cmd::XfAssign { deck: 1, side: 0 });
    r.run(24000);
    let p = r.run(24000);
    assert!(p[0] > 0.1, "deck 2 no lado A: toca com o crossfader à esquerda");
}

#[test]
fn fone_mono_dividido() {
    let mut r = rig();
    r.send(Cmd::Load { deck: 0, track: track(128.0) });
    r.send(Cmd::PlayToggle(0));
    r.send(Cmd::Pfl { deck: 0, on: true });
    r.send(Cmd::Fader { deck: 0, v: 0.0 });
    r.send(Cmd::HpSplit(true));
    r.run(48000);
    let p = r.run(24000);
    assert!(p[2] > 0.1, "esquerdo: o CUE");
    assert!(p[3] < 1e-3, "direito: o master (mudo com o fader fechado)");
}

#[test]
fn saidas_master_e_fone_separadas() {
    let mut r = rig();
    r.send(Cmd::Load { deck: 0, track: track(128.0) });
    r.send(Cmd::PlayToggle(0));
    r.send(Cmd::Pfl { deck: 0, on: true });
    r.send(Cmd::Fader { deck: 0, v: 0.0 });
    r.send(Cmd::HeadphoneMix(0.0));
    r.run(48000);
    let p = r.run(24000);
    assert!(p[0] < 1e-3 && p[1] < 1e-3, "fader fechado: master (1-2) deve ficar mudo");
    assert!(p[2] > 0.1 && p[3] > 0.1, "PFL ligado: o fone (3-4) deve tocar mesmo com o fader fechado");

    r.send(Cmd::Pfl { deck: 0, on: false });
    r.run(24000);
    let p = r.run(24000);
    assert!(p[2] < 1e-3, "PFL desligado e mix só cue: fone mudo");
}

#[test]
fn sync_iguala_bpm_e_fase() {
    let mut r = rig();
    r.send(Cmd::Load { deck: 0, track: track(128.0) });
    r.send(Cmd::Load { deck: 1, track: Arc::new(synthetic(30.0, FS, 120.0, 0.4)) });
    r.send(Cmd::PlayToggle(0));
    r.send(Cmd::PlayToggle(1));
    r.run(48000);
    r.send(Cmd::Sync(1));
    r.run(4096);
    let s = *r.snap.lock();
    let (a, b) = (s.decks[0], s.decks[1]);
    assert!((a.bpm - b.bpm).abs() < 0.01, "BPM depois do sync: {} vs {}", a.bpm, b.bpm);
    let fase = |d: &crate::shared::DeckSnap| {
        let bl = d.sr * 60.0 / d.bpm_track;
        let first = if d.bpm_track == 128.0 { 0.25 } else { 0.4 } * d.sr;
        ((d.pos - first) / bl).rem_euclid(1.0)
    };
    let diff = (fase(&a) - fase(&b)).abs();
    assert!(diff.min(1.0 - diff) < 0.02, "fase depois do sync difere {diff}");
    assert!(b.sync_ok, "LED de sync deveria acender");
}

#[test]
fn comandos_com_deck_invalido_nao_quebram() {
    let mut r = rig();
    r.send(Cmd::Load { deck: 9, track: track(128.0) });
    r.send(Cmd::PlayToggle(7));
    r.send(Cmd::FxActive { deck: 5, slot: 0, on: true });
    r.send(Cmd::SamplerStop(40));
    r.run(4096);
}

#[test]
fn batidas_incluem_uma_e_meia() {
    assert_eq!(step_beats(1.0, 1), 1.5);
    assert_eq!(step_beats(1.5, 1), 2.0);
    assert_eq!(step_beats(1.0 / 8.0, -1), 1.0 / 16.0);
    assert_eq!(step_beats(1.0 / 16.0, -1), 1.0 / 32.0, "eco robô");
    assert_eq!(step_beats(1.0 / 64.0, -1), 1.0 / 64.0, "não passa do mínimo");
    assert_eq!(step_beats(32.0, 1), 32.0, "não passa do máximo");
    assert_eq!(beats_label(1.0 / 64.0), "1/64");
    assert_eq!(beats_label(1.5), "1 1/2");
    assert_eq!(beats_label(0.125), "1/8");
    assert_eq!(beats_label(0.75), "3/4");
    assert_eq!(beats_label(2.0), "2");
}

#[test]
fn forca_zero_nao_muda_o_som() {
    let mut seed = 11u32;
    let so: Option<String> = std::env::var("DJOS_SO").ok();
    for kind in FxKind::ALL {
        if so.as_ref().is_some_and(|x| *x != format!("{kind:?}")) {
            continue;
        }
        let mut f = FxSlot::new(kind, FS as f32);
        f.set_level(0.0);
        f.set_active(true);
        let ctx = FxCtx { beat_len: 22500.0, beat_pos: 0.0 };
        for x in noise(4800, &mut seed) {
            let y = f.process(x, &ctx);
            assert!((y[0] - x[0]).abs() < 1e-6, "{kind:?} com força 0 mudou o som");
        }
    }
}

#[test]
fn um_efeito_por_deck() {
    // O modo normal usa só o primeiro (ECHO de fábrica); os outros dois são do modo REV1 original.
    let d = Deck::new(FS);
    assert_eq!(d.fx.len(), 3);
    assert_eq!(d.fx.each_ref().map(|f| f.kind), [FxKind::Echo, FxKind::Reverb, FxKind::Flanger]);
    assert!(d.fx.iter().all(|f| !f.active));
}

#[test]
fn restaura_cue_hotcues_e_loop_salvos() {
    let mut d = deck_with(120.0);
    let mut hc = [None; 8];
    hc[2] = Some(3.0 * FS);
    d.restore(Some(5.0 * FS), hc, Some((6.0 * FS, 8.0 * FS, 4.0)));
    assert_eq!(d.cue, 5.0 * FS);
    assert_eq!(d.pos, 5.0 * FS, "parado: vai para o cue salvo");
    assert_eq!(d.hotcues[2], Some(3.0 * FS));
    assert!(!d.loop_on, "loop salvo fica desligado");
    d.reloop_exit();
    assert!(d.loop_on && d.pos == 6.0 * FS, "RELOOP usa o loop salvo");
}

#[test]
fn bluetooth_recebe_o_master_e_o_fio_pode_atrasar() {
    let mut r = rig();
    let (bt_tx, mut bt_rx) = rtrb::RingBuffer::<[f32; 2]>::new(1 << 18);
    r.send(Cmd::BtAttach(bt_tx));
    r.send(Cmd::BtSource(1));
    r.send(Cmd::MasterDelay(100.0));
    r.run(48000); // atraso assenta antes de tocar
    while bt_rx.pop().is_ok() {}
    r.send(Cmd::Load { deck: 0, track: track(120.0) });
    r.send(Cmd::Crossfader(0.0));
    r.send(Cmd::PlayToggle(0));
    // Roda e guarda o master com fio (canal 0) e o que foi para o Bluetooth.
    let mut wired = Vec::new();
    let mut buf = vec![0.0f32; 512 * 4];
    for _ in 0..40 {
        r.engine.process(&mut buf, 4);
        wired.extend(buf.chunks_exact(4).map(|f| f[0]));
    }
    let bt: Vec<f32> = std::iter::from_fn(|| bt_rx.pop().ok()).map(|f| f[0]).collect();
    assert_eq!(bt.len(), wired.len(), "o Bluetooth recebe um quadro por quadro do motor");
    let onset = |v: &[f32]| v.iter().position(|x| x.abs() > 0.3).expect("clique da batida");
    let delay = onset(&wired) as i64 - onset(&bt) as i64;
    assert!((delay - 4800).abs() < 60, "o master com fio deveria sair 100 ms (4800 quadros) depois; saiu {delay}");
    r.send(Cmd::BtDetach);
    r.run(512);
}

/// Frequência dominante pelos cruzamentos de zero (subindo) num trecho.
fn freq(samples: &[[f32; 2]]) -> f64 {
    let ups = samples.windows(2).filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0).count();
    ups as f64 / (samples.len() as f64 / FS)
}

fn tone_deck(keylock: bool) -> Deck {
    let mut d = Deck::new(FS);
    // Só a senoide de 220 Hz (a primeira batida fica depois do fim: sem cliques).
    d.load(Arc::new(synthetic(30.0, FS, 120.0, 100.0)));
    d.keylock = keylock;
    d.pos = FS;
    d.set_tempo_fader(1.0); // +8%
    d.play_toggle();
    d
}

#[test]
fn keylock_mantem_o_tom_e_muda_o_andamento() {
    let mut sem = tone_deck(false);
    let out = render(&mut sem, 72000);
    let f_sem = freq(&out[24000..]);
    assert!((f_sem - 237.6).abs() < 2.0, "sem keylock o tom sobe 8% (deu {f_sem:.1} Hz)");

    let mut com = tone_deck(true);
    let start = com.pos;
    let out = render(&mut com, 72000);
    let f_com = freq(&out[24000..]);
    assert!((f_com - 220.0).abs() < 2.0, "com keylock o tom fica em 220 Hz (deu {f_com:.1} Hz)");
    let advanced = (com.pos - start) / 72000.0;
    assert!((advanced - 1.08).abs() < 1e-6, "o andamento acelera 8% (andou {advanced:.4}x)");
    // Volume parecido com o original (a janela soma 1).
    let peak = out[24000..].iter().fold(0.0f32, |a, s| a.max(s[0].abs()));
    assert!((peak - 0.3).abs() < 0.05, "volume do keylock: {peak}");
}

#[test]
fn pre_escuta_sai_so_no_fone() {
    let mut r = rig();
    let (mut tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(48000 * 2);
    for _ in 0..48000 * 2 - 1 {
        let _ = tx.push([0.4, 0.4]);
    }
    // Knob CUE/MASTER todo no master: a pré-escuta tem que ser ouvida mesmo assim.
    r.send(Cmd::HeadphoneMix(1.0));
    r.send(Cmd::PreviewAttach(rx));
    let p = r.run(24000);
    assert!(p[0] < 1e-4 && p[1] < 1e-4, "nada no master ({:?})", p);
    assert!(p[2] > 0.1 && p[3] > 0.1, "no fone ({:?})", p);
    r.send(Cmd::PreviewDetach);
    r.run(4800);
    let p = r.run(4800);
    assert!(p[2] < 1e-4, "parou, o fone fica quieto ({:?})", p);
}

/// Pré-escuta com `nivel` no fone, botão do fone em `botao`: pico do fone (canais 3-4).
fn pico_do_fone(nivel: f32, botao: f32, reforco: bool) -> f32 {
    let mut r = rig();
    let (mut tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(48000 * 2);
    for k in 0..48000 * 2 - 1 {
        let x = nivel * (k as f32 * 0.05).sin();
        let _ = tx.push([x, x]);
    }
    r.send(Cmd::FoneReforco(reforco));
    r.send(Cmd::HeadphoneLevel(botao));
    r.send(Cmd::PreviewAttach(rx));
    r.run(24000);
    let p = r.run(24000);
    p[2].max(p[3])
}

#[test]
fn fone_com_reforco_sobe_sem_estourar() {
    // Música baixa: no meio do botão o reforço dobra o volume (0 dB em vez de -6 dB).
    let (normal, forte) = (pico_do_fone(0.2, 0.5, false), pico_do_fone(0.2, 0.5, true));
    assert!((forte / normal - 2.0).abs() < 0.1, "meio do botão: +6 dB com o reforço ({normal:.3} → {forte:.3})");
    // No máximo, +12 dB.
    let (normal, forte) = (pico_do_fone(0.1, 1.0, false), pico_do_fone(0.1, 1.0, true));
    assert!((forte / normal - 2.0).abs() < 0.1, "máximo: +12 dB em vez de +6 dB ({normal:.3} → {forte:.3})");
    // Música alta com o botão no máximo: o limitador segura, não passa da escala.
    let alto = pico_do_fone(0.9, 1.0, true);
    assert!(alto <= 1.0 && alto > 0.7, "limitador do fone segura os picos ({alto:.3})");
}

#[test]
fn limite_do_fone_vira_o_maximo_do_botao() {
    // Limite 88%: o botão no máximo soa igual ao botão em 88% sem limite.
    let mut r = rig();
    let (mut tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(48000 * 2);
    for k in 0..48000 * 2 - 1 {
        let x = 0.1 * (k as f32 * 0.05).sin();
        let _ = tx.push([x, x]);
    }
    r.send(Cmd::FoneReforco(false));
    r.send(Cmd::FoneLimite(0.88));
    r.send(Cmd::HeadphoneLevel(1.0));
    r.send(Cmd::PreviewAttach(rx));
    r.run(24000);
    let p = r.run(24000);
    let limitado = p[2].max(p[3]);
    let sem_limite = pico_do_fone(0.1, 0.88, false);
    assert!((limitado / sem_limite - 1.0).abs() < 0.03, "máximo com limite = 88% sem limite ({limitado:.3} x {sem_limite:.3})");
}

#[test]
fn celular_no_master_abaixa_quando_um_deck_toca() {
    let mut r = rig();
    let (mut tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(48000 * 8);
    for _ in 0..48000 * 8 - 1 {
        let _ = tx.push([0.3, 0.3]);
    }
    r.send(Cmd::AmbientVolume(1.0));
    r.send(Cmd::LineInRoute(None));
    r.send(Cmd::LineInAttach(rx));
    r.run(48000);
    let p = r.run(24000);
    assert!(p[0] > 0.2, "sem deck tocando o celular sai no master ({})", p[0]);
    // Deck tocando com o fader aberto, mas com o crossfader fechado para ele: só o celular mudaria.
    r.send(Cmd::Load { deck: 1, track: track(128.0) });
    r.send(Cmd::Crossfader(0.0));
    r.send(Cmd::PlayToggle(1));
    r.run(48000 * 3);
    let p = r.run(24000);
    assert!(p[0] < 0.01, "com um deck tocando o celular abaixa sozinho ({})", p[0]);
}

#[test]
fn celular_entra_no_deck_4_pelo_fader_e_no_fone() {
    let mut r = rig();
    let (mut tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(48000 * 4);
    for _ in 0..48000 * 4 - 1 {
        let _ = tx.push([0.3, 0.3]);
    }
    r.send(Cmd::LineInRoute(Some(3)));
    r.send(Cmd::LineInAttach(rx));
    r.send(Cmd::Fader { deck: 3, v: 0.0 });
    r.send(Cmd::Pfl { deck: 3, on: true });
    r.run(24000);
    let p = r.run(12000);
    assert!(p[0] < 0.01, "fader fechado: nada no master ({})", p[0]);
    assert!(p[2] > 0.1, "CUE do deck 4 manda o celular para o fone ({})", p[2]);
    assert!(r.snap.lock().decks[3].live, "tela mostra o deck 4 como celular");
    r.send(Cmd::Fader { deck: 3, v: 1.0 });
    r.run(12000);
    let p = r.run(12000);
    assert!(p[0] > 0.1, "fader aberto: celular no master ({})", p[0]);
}

#[test]
fn celular_no_master_como_ambiente() {
    let mut r = rig();
    let (mut tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(48000 * 4);
    for _ in 0..48000 * 4 - 1 {
        let _ = tx.push([0.3, 0.3]);
    }
    r.send(Cmd::AmbientVolume(1.0));
    r.send(Cmd::LineInRoute(None));
    r.send(Cmd::LineInAttach(rx));
    r.run(48000);
    let p = r.run(12000);
    assert!(p[0] > 0.2, "celular sai no master ({})", p[0]);
    assert!(!r.snap.lock().decks[3].live);
}

#[test]
fn backspin_segue_o_prato_solto_e_depois_volta_a_tocar() {
    let mut d = deck_with(128.0);
    d.vinyl = true;
    d.play_toggle();
    render(&mut d, 48000);
    let start = d.pos;
    // Segura o prato, puxa para trás e solta.
    d.jog_touch(true);
    d.jog_scratch(-60.0);
    render(&mut d, 256);
    d.jog_touch(false);
    // O prato solto continua girando para trás por inércia (a REV1 manda como lateral), cada vez
    // mais devagar, por 0,4 s.
    let after_release = d.pos;
    for i in 0..40 {
        d.jog_bend(-(40.0 - i as f64) * 0.5);
        render(&mut d, 480);
    }
    assert!(d.pos < after_release - 0.3 * 48000.0 * 0.1, "seguiu o prato para trás depois de soltar ({} → {})", after_release, d.pos);
    assert!(d.pos < start, "a música voltou");
    // O prato parou: em menos de meio segundo volta a tocar normal, para a frente.
    render(&mut d, 24000);
    let p = d.pos;
    render(&mut d, 48000);
    let speed = (d.pos - p) / 48000.0;
    assert!((speed - 1.0).abs() < 0.02, "voltou à velocidade normal ({speed:.3})");
}

#[test]
fn backspin_dentro_do_loop_fica_no_loop() {
    let mut d = deck_with(128.0);
    d.play_toggle();
    render(&mut d, 48000);
    d.loop_auto(4.0);
    let (a, b) = (d.loop_in.unwrap(), d.loop_out.unwrap());
    render(&mut d, 4800);
    // Backspin forte: puxa para trás e solta girando por mais de um loop inteiro.
    d.jog_touch(true);
    d.jog_scratch(-200.0);
    render(&mut d, 256);
    d.jog_touch(false);
    for i in 0..60 {
        d.jog_bend(-(60.0 - i as f64) * 2.0);
        render(&mut d, 480);
        assert!(d.pos >= a - 1.0 && d.pos <= b + 1.0, "saiu do loop no backspin: {} fora de {a}..{b}", d.pos);
    }
    render(&mut d, 48000);
    assert!(d.loop_on && d.pos >= a && d.pos <= b, "continua no loop depois do backspin");
}

#[test]
fn mao_parada_no_prato_fica_muda_e_freia_sem_voltar() {
    let mut d = deck_with(128.0);
    d.play_toggle();
    render(&mut d, 48000);
    d.jog_touch(true);
    // Freando: a música só anda para a frente (não passa do ponto e volta).
    let mut last = d.pos;
    for _ in 0..40 {
        render(&mut d, 64);
        assert!(d.pos >= last - 1e-6, "voltou para trás ao segurar o prato");
        last = d.pos;
    }
    // Mão parada: silêncio (nada de zumbido nem de tensão contínua na saída).
    render(&mut d, 4800);
    let out = render(&mut d, 24000);
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s[0].abs()));
    assert!(peak < 1e-3, "mão parada no prato deveria ficar muda ({peak})");
    // Mexendo devagar com a mão, o som anda junto e chega onde a mão parou.
    let start = d.pos;
    for _ in 0..20 {
        d.jog_scratch(3.0);
        render(&mut d, 240);
    }
    render(&mut d, 9600);
    let moved = (d.pos - start) / 48000.0;
    let hand = 60.0 / 720.0 * 1.8;
    assert!((moved - hand).abs() < 0.002, "o som parou onde a mão parou ({moved:.4} s × {hand:.4} s)");
}

#[test]
fn limitador_segura_o_master_sem_distorcer() {
    // Dois decks no máximo, EQ de grave em cima e master no máximo: soma muito acima de 0 dB.
    let mut r = rig();
    for d in 0..2 {
        r.send(Cmd::Load { deck: d, track: Arc::new(synthetic(30.0, FS, 128.0, 0.9)) });
        r.send(Cmd::Fader { deck: d, v: 1.0 });
        r.send(Cmd::Trim { deck: d, v: 1.0 });
        r.send(Cmd::Eq { deck: d, band: 0, v: 1.0 });
        r.send(Cmd::PlayToggle(d));
    }
    r.send(Cmd::Crossfader(0.5));
    r.send(Cmd::MasterLevel(1.0));
    r.run(24000);
    let p = r.run(48000);
    assert!(p[0] <= Limiter::THRESHOLD + 0.001 && p[1] <= Limiter::THRESHOLD + 0.001, "master nunca passa do teto ({:?})", p);
    assert!(p[0] > 0.8, "mas continua alto ({:?})", p);
    assert!(r.snap.lock().master_limit < 0.9, "a tela mostra que está limitando");
}

#[test]
fn ganho_automatico_nivela_musicas_alta_e_baixa() {
    // Mesma música, uma "masterizada" 7 dB mais alta: com o ganho automático as duas saem iguais.
    let mut alta = synthetic(10.0, FS, 128.0, 0.25);
    let mut baixa = synthetic(10.0, FS, 128.0, 0.25);
    let g = 10f32.powf(-7.0 / 20.0);
    baixa.data.iter_mut().for_each(|x| *x *= g);
    // Volumes como os medidos na análise (dentro da faixa de correção).
    alta.loudness = -5.0;
    baixa.loudness = -12.0;
    let mut d1 = Deck::new(FS);
    let mut d2 = Deck::new(FS);
    d1.load(Arc::new(alta));
    d2.load(Arc::new(baixa));
    assert!((d2.auto_gain_db() - d1.auto_gain_db() - 7.0).abs() < 0.2, "correções diferem em 7 dB");
    d1.play_toggle();
    d2.play_toggle();
    // Mede depois de a correção assentar (ela entra suave, em ~10 ms).
    let peak = |d: &mut Deck| {
        render(d, 4800);
        render(d, 48000).iter().fold(0.0f32, |a, s| a.max(s[0].abs()))
    };
    let (p1, p2) = (peak(&mut d1), peak(&mut d2));
    assert!((20.0 * (p1 / p2).log10()).abs() < 0.3, "saem no mesmo nível ({p1:.3} vs {p2:.3})");
    // Desligado: a diferença original volta.
    d1.set_auto_gain(false);
    d2.set_auto_gain(false);
    let (p1, p2) = (peak(&mut d1), peak(&mut d2));
    assert!((20.0 * (p1 / p2).log10() - 7.0).abs() < 0.3, "sem ganho automático: 7 dB de diferença");
}

#[test]
fn gravacao_recebe_o_master() {
    let mut r = rig();
    let (tx, mut rx) = rtrb::RingBuffer::<[f32; 2]>::new(48000 * 2);
    r.send(Cmd::Load { deck: 0, track: track(128.0) });
    r.send(Cmd::Crossfader(0.0));
    r.send(Cmd::PlayToggle(0));
    r.send(Cmd::RecAttach(tx));
    let p = r.run(24064);
    let mut n = 0;
    let mut peak = 0.0f32;
    while let Ok(f) = rx.pop() {
        n += 1;
        peak = peak.max(f[0].abs());
    }
    assert_eq!(n, 24064, "um quadro gravado por quadro tocado");
    assert!((peak - p[0]).abs() < 1e-6, "grava o mesmo que sai no master ({peak} vs {})", p[0]);
    r.send(Cmd::RecDetach);
    r.run(4096);
    assert!(rx.pop().is_err(), "parou de gravar");
}

#[test]
fn slip_no_scratch_volta_onde_a_musica_estaria() {
    let mut d = deck_with(128.0);
    d.set_slip(true);
    d.play_toggle();
    render(&mut d, 48000);
    let t0 = d.pos;
    // Segura o prato, faz um scratch para trás e solta parado: meio segundo depois do toque.
    d.jog_touch(true);
    for _ in 0..10 {
        d.jog_scratch(-8.0);
        render(&mut d, 960);
    }
    render(&mut d, 4800);
    assert!(d.snapshot().slip_pos.is_some(), "slip ativo durante o scratch");
    d.jog_touch(false);
    render(&mut d, 4800);
    let elapsed = (9600 + 4800 + 4800) as f64;
    assert!(d.snapshot().slip_pos.is_none(), "slip acaba quando o prato para");
    assert!((d.pos - (t0 + elapsed)).abs() < 600.0, "voltou para {} e não para {}", d.pos, t0 + elapsed);
    assert!(d.playing);
}

#[test]
fn slip_no_loop_sai_onde_a_musica_estaria() {
    let mut d = deck_with(128.0);
    d.set_slip(true);
    d.play_toggle();
    render(&mut d, 48000);
    d.loop_auto(1.0);
    let start = d.loop_in.unwrap();
    let t0 = d.pos;
    render(&mut d, 96000); // 2 s rodando num loop de 1 batida
    assert!(d.pos < start + d.beat_len() + 1.0, "ficou no loop");
    d.loop_toggle();
    render(&mut d, 64);
    assert!((d.pos - (t0 + 96000.0 + 64.0)).abs() < 2.0, "saiu do loop em {} e não em {}", d.pos, t0 + 96064.0);
}

#[test]
fn sem_slip_tudo_continua_como_antes() {
    let mut d = deck_with(128.0);
    d.play_toggle();
    render(&mut d, 48000);
    d.loop_auto(1.0);
    let (a, b) = (d.loop_in.unwrap(), d.loop_out.unwrap());
    render(&mut d, 96000);
    d.loop_toggle();
    render(&mut d, 64);
    assert!(d.pos >= a && d.pos <= b + 64.0, "sem slip, sai do loop de onde está ({})", d.pos);
    assert!(d.snapshot().slip_pos.is_none());
}

#[test]
fn slip_cancela_no_hotcue_e_no_pause() {
    let mut d = deck_with(128.0);
    d.set_slip(true);
    d.hotcues[0] = Some(1000.0);
    d.play_toggle();
    render(&mut d, 48000);
    d.loop_auto(1.0);
    render(&mut d, 4800);
    d.hotcue(0, true);
    d.hotcue(0, false);
    assert!(d.snapshot().slip_pos.is_none(), "hotcue é pulo de propósito");
    d.loop_toggle();
    d.loop_toggle();
    assert!(d.snapshot().slip_pos.is_some());
    d.play_toggle();
    render(&mut d, 64);
    assert!(d.snapshot().slip_pos.is_none(), "pausar acaba o slip");
}

// ------------------------------------------------------------- comparação de som (para ouvir)

/// WAV estéreo em ponto flutuante (32 bits), sem perder nada do que o motor gerou.
fn write_wav_f32(path: &std::path::Path, sr: u32, frames: &[[f32; 2]]) {
    let data_len = (frames.len() * 8) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes()); // ponto flutuante
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&sr.to_le_bytes());
    b.extend_from_slice(&(sr * 8).to_le_bytes());
    b.extend_from_slice(&8u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for f in frames {
        b.extend_from_slice(&f[0].to_le_bytes());
        b.extend_from_slice(&f[1].to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// Passa uma música de verdade pelo motor (como no aparelho: 48 kHz, ganho automático ligado,
/// EQ no meio, fader e master como saem de fábrica) e grava o master e o fone em WAV, mais o
/// trecho do arquivo original, para comparar de ouvido. Diz quanto tempo o limitador trabalhou.
///
/// DJOS_SOM_MUSICA=<arquivo> DJOS_SOM_SAIDA=<pasta> DJOS_SOM_NOME=<prefixo>
/// cargo test --release comparacao_de_som -- --ignored --nocapture
#[test]
#[ignore]
fn comparacao_de_som() {
    let (Some(musica), Some(saida)) = (std::env::var_os("DJOS_SOM_MUSICA"), std::env::var_os("DJOS_SOM_SAIDA")) else { return };
    let nome = std::env::var("DJOS_SOM_NOME").unwrap_or_else(|_| "dj-os".into());
    let saida = std::path::PathBuf::from(saida);
    std::fs::create_dir_all(&saida).unwrap();
    let t = Arc::new(crate::track::load(std::path::Path::new(&musica), true).unwrap());
    let (ini, dur) = (60.0, 40.0);
    // Trecho do original (na taxa do arquivo).
    let a = (ini * t.sr) as usize;
    let b = ((ini + dur) * t.sr) as usize;
    let orig: Vec<[f32; 2]> = (a..b.min(t.frames)).map(|i| [t.data[i * 2], t.data[i * 2 + 1]]).collect();
    write_wav_f32(&saida.join("0-original.wav"), t.sr as u32, &orig);

    let mut r = rig();
    r.send(Cmd::AutoGain(true));
    // DJOS_SOM_MASTER=<0..1> põe o botão MASTER nessa posição; DJOS_SOM_REFORCO=1 usa o modo antigo (+6 dB).
    if let Some(m) = std::env::var("DJOS_SOM_MASTER").ok().and_then(|v| v.parse::<f32>().ok()) {
        r.send(Cmd::MasterBoost(std::env::var_os("DJOS_SOM_REFORCO").is_some()));
        r.send(Cmd::MasterLevel(m));
    }
    r.send(Cmd::Load { deck: 0, track: t.clone() });
    r.send(Cmd::Fader { deck: 0, v: 1.0 });
    r.send(Cmd::Crossfader(0.5));
    r.send(Cmd::Pfl { deck: 0, on: true });
    r.send(Cmd::PlayToggle(0));
    let mut buf = vec![0.0f32; 512 * 4];
    let (mut master, mut fone) = (Vec::new(), Vec::new());
    let (mut blocos, mut limitando, mut reducao) = (0usize, 0usize, 1.0f32);
    let total = ((ini + dur) * FS) as usize / 512;
    let pular = (ini * FS) as usize / 512;
    for k in 0..total {
        r.engine.process(&mut buf, 4);
        if k >= pular {
            for f in buf.chunks_exact(4) {
                master.push([f[0], f[1]]);
                fone.push([f[2], f[3]]);
            }
            blocos += 1;
            let s = r.snap.lock();
            // Quanto o limitador abaixou neste bloco (só conta o que dá para ouvir: mais de 0,5 dB).
            if s.master_limit < 0.944 {
                limitando += 1;
            }
            reducao = reducao.min(s.master_limit);
        }
    }
    let pico = master.iter().fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
    write_wav_f32(&saida.join(format!("{nome}-master.wav")), FS as u32, &master);
    write_wav_f32(&saida.join(format!("{nome}-fone.wav")), FS as u32, &fone);
    println!(
        "LUFS da música {:.1} · pico do arquivo {:.3} · ganho automático {:+.1} dB · pico do master {:.3} · limitador abaixando mais de 0,5 dB em {:.0}% do tempo (no máximo {:.1} dB)",
        t.loudness,
        t.data.iter().fold(0.0f32, |m, x| m.max(x.abs())),
        crate::loudness::gain_db(t.loudness),
        pico,
        100.0 * limitando as f64 / blocos.max(1) as f64,
        -20.0 * reducao.log10()
    );
}

// ------------------------------------------------------------------ funções das CDJs

#[test]
fn quantize_poe_cue_hotcue_e_loop_na_batida() {
    // 128 BPM, primeira batida em 0,25 s: batida = 22500 frames.
    let mut d = deck_with(128.0);
    d.quantize = true;
    let bl = 60.0 / 128.0 * FS;
    let batida = |k: f64| 0.25 * FS + k * bl;
    // CUE parado fora da batida: cai na batida mais perto e o deck vai para lá.
    d.pos = batida(10.0) + 0.3 * bl;
    d.cue_button(true);
    d.cue_button(false);
    assert!((d.cue - batida(10.0)).abs() < 1.0, "cue na batida 10");
    assert!(d.at_cue());
    // Hot cue marcado tocando, um pouco depois da batida: fica na batida.
    d.pos = batida(20.0) + 0.2 * bl;
    d.hotcue(0, true);
    d.hotcue(0, false);
    assert!((d.hotcues[0].unwrap() - batida(20.0)).abs() < 1.0);
    // Loop in/out manual: fecha em batidas inteiras.
    d.pos = batida(4.0) + 0.1 * bl;
    d.loop_in_point();
    d.pos = batida(7.8);
    d.loop_out_point();
    assert!((d.loop_in.unwrap() - batida(4.0)).abs() < 1.0);
    assert!((d.loop_beats - 4.0).abs() < 1e-9, "3,7 batidas viram 4");
}

#[test]
fn quantize_pula_para_o_hot_cue_sem_perder_a_fase() {
    let mut d = deck_with(128.0);
    d.quantize = true;
    let bl = 60.0 / 128.0 * FS;
    let batida = |k: f64| 0.25 * FS + k * bl;
    d.hotcues[1] = Some(batida(32.0));
    d.play();
    // Tocando a 30% da batida 8: o pulo cai a 30% da batida 32 (o tempo continua no lugar).
    d.pos = batida(8.0) + 0.3 * bl;
    d.hotcue(1, true);
    d.hotcue(1, false);
    assert!((d.pos - (batida(32.0) + 0.3 * bl)).abs() < 1.0);
    assert!(d.playing);
    // Sem QUANTIZE: cai exatamente no hot cue.
    d.quantize = false;
    d.pos = batida(8.0) + 0.3 * bl;
    d.hotcue(1, true);
    assert!((d.pos - batida(32.0)).abs() < 1.0);
}

#[test]
fn reverse_toca_para_tras_e_slip_volta_onde_estaria() {
    let mut d = deck_with(128.0);
    d.pos = 10.0 * FS;
    d.play();
    d.set_reverse(true);
    render(&mut d, 48000);
    assert!((d.pos - 9.0 * FS).abs() < 200.0, "1 s para trás: {}", d.pos / FS);
    d.set_reverse(false);
    render(&mut d, 4800);
    assert!(d.pos > 9.0 * FS);
    // Com slip (censor): desligar o REVERSE volta para onde a música estaria.
    d.set_slip(true);
    d.pos = 10.0 * FS;
    d.set_reverse(true);
    render(&mut d, 24000);
    d.set_reverse(false);
    render(&mut d, 64);
    assert!((d.pos - 10.5 * FS).abs() < 400.0, "volta em 10,5 s: {}", d.pos / FS);
    // REVERSE chegando no começo: para.
    d.set_slip(false);
    d.pos = 0.2 * FS;
    d.set_reverse(true);
    render(&mut d, 24000);
    assert!(!d.playing && d.pos == 0.0);
}

#[test]
fn freio_para_devagar_e_play_cancela() {
    let mut d = deck_with(128.0);
    d.pos = 5.0 * FS;
    d.play();
    d.brake();
    render(&mut d, (0.5 * FS) as usize);
    assert!(d.playing, "no meio do freio ainda anda");
    let andou = d.pos - 5.0 * FS;
    assert!(andou > 0.2 * FS && andou < 0.45 * FS, "anda menos que tocando normal: {}", andou / FS);
    render(&mut d, (0.6 * FS) as usize);
    assert!(!d.playing, "parou em 1 s");
    // PLAY durante o freio: volta a tocar normal.
    d.play();
    d.brake();
    render(&mut d, 4800);
    d.play_toggle();
    let p0 = d.pos;
    render(&mut d, 48000);
    assert!(d.playing && (d.pos - p0 - FS).abs() < 100.0);
}

#[test]
fn play_na_batida_entra_na_fase_do_outro_deck() {
    let fase = |d: &crate::shared::DeckSnap, first: f64| ((d.pos - first * d.sr) / (d.sr * 60.0 / d.bpm_track)).rem_euclid(1.0);
    for ligado in [true, false] {
        let mut r = rig();
        r.send(Cmd::SmartPlay(ligado));
        r.send(Cmd::Load { deck: 0, track: track(128.0) });
        r.send(Cmd::Load { deck: 1, track: track(128.0) });
        r.send(Cmd::PlayToggle(0));
        // Deck 1 tocando a 0,3 de batida fora da grade do deck 2 (parado no cue, na batida).
        r.run(48000 + 22500 * 3 / 10);
        r.send(Cmd::PlayToggle(1));
        r.run(512);
        let s = *r.snap.lock();
        let diff = (fase(&s.decks[0], 0.25) - fase(&s.decks[1], 0.25)).abs();
        let diff = diff.min(1.0 - diff);
        if ligado {
            assert!(diff < 0.02, "entrou na batida: diferença {diff}");
        } else {
            assert!(diff > 0.2, "sem o play na batida, começa do cue: {diff}");
        }
    }
}

#[test]
fn tom_muda_sem_mudar_a_velocidade() {
    // Pitch em 0, tom +12 (uma oitava): 440 Hz, andando na velocidade normal.
    for (keylock, semis, hz, anda) in [(false, 12.0, 440.0, 1.0), (true, -12.0, 110.0 * 1.08, 1.08), (false, 0.0, 220.0, 1.0)] {
        let mut d = tone_deck(keylock);
        if anda == 1.0 {
            d.set_tempo_fader(0.5);
        }
        d.key_shift = semis;
        let start = d.pos;
        let out = render(&mut d, 72000);
        let f = freq(&out[24000..]);
        let alvo = if keylock { 110.0 } else { hz };
        assert!((f - alvo).abs() < alvo * 0.02, "tom {semis:+}: {f:.1} Hz, esperado {alvo:.1}");
        let andou = (d.pos - start) / 72000.0;
        assert!((andou - anda).abs() < 1e-3, "velocidade não muda com o tom: {andou:.4}");
    }
}

#[test]
fn roll_brake_e_backspin() {
    let bl = 22500.0f32; // 128 BPM
    let ctx = FxCtx { beat_len: bl, beat_pos: 0.0 };
    // Rampa: cada amostra diz de onde ela veio.
    let x = |i: usize| [i as f32 / 1e6, i as f32 / 1e6];

    // ROLL de 1/2 batida: depois de gravar a primeira meia batida, repete ela.
    let mut f = FxSlot::new(FxKind::Roll, FS as f32);
    f.set_level(1.0);
    f.set_active(true);
    let mut out = Vec::new();
    for i in 0..60000 {
        out.push(f.process(x(i), &ctx)[0]);
    }
    let meia = (bl / 2.0) as usize;
    let (a, b) = (out[meia + 3000], out[2 * meia + 3000]);
    assert!((a - b).abs() < 0.002, "repete a cada meia batida: {a} vs {b}");
    assert!(out[50000] < 0.02, "não anda com a música (fica no começo): {}", out[50000]);

    // BRAKE de 1 batida: anda cada vez mais devagar e para em silêncio.
    let mut f = FxSlot::new(FxKind::Brake, FS as f32);
    f.beats = 1.0;
    f.set_level(1.0);
    f.set_active(true);
    let mut out = Vec::new();
    for i in 0..30000 {
        out.push(f.process([1.0, 1.0], &ctx)[0]);
        let _ = i;
    }
    assert!(out[(bl * 1.05) as usize..].iter().all(|v| v.abs() < 1e-3), "parado = silêncio");

    // BACKSPIN: volta pelo som de antes de ligar.
    let mut f = FxSlot::new(FxKind::Backspin, FS as f32);
    f.set_level(1.0);
    assert!(f.sounding(), "escuta sempre (precisa do som de antes)");
    for i in 0..48000 {
        assert_eq!(f.process(x(i), &ctx), x(i), "desligado: passa direto");
    }
    f.set_active(true);
    let mut ultimo = f32::MAX;
    for i in 48000..(48000 + 8000) {
        let y = f.process(x(i), &ctx)[0];
        if i > 48000 + 400 {
            assert!(y <= ultimo + 1e-6, "anda para trás");
        }
        ultimo = y;
    }
    assert!(ultimo < 0.048 - 0.01 && ultimo > 0.005, "voltou pelo som de antes de ligar (e não para o silêncio): {ultimo}");
}

#[test]
fn no_ar_considera_o_crossfader() {
    let mut r = rig();
    r.send(Cmd::Load { deck: 0, track: track(128.0) });
    r.send(Cmd::Load { deck: 1, track: track(128.0) });
    r.send(Cmd::PlayToggle(0));
    r.send(Cmd::PlayToggle(1));
    r.send(Cmd::Crossfader(0.0)); // todo no lado A (deck 1)
    r.run(48000);
    let s = *r.snap.lock();
    assert!(s.decks[0].no_ar, "deck 1 no lado aberto do crossfader");
    assert!(!s.decks[1].no_ar, "deck 2 tocando com o fader em cima, mas o crossfader fechou ele");
    r.send(Cmd::Crossfader(0.5));
    r.send(Cmd::Fader { deck: 0, v: 0.0 });
    r.run(48000);
    let s = *r.snap.lock();
    assert!(!s.decks[0].no_ar && s.decks[1].no_ar, "fader do canal fechado também tira do ar");
}

#[test]
fn roll_escolhido_com_a_alavanca_empurrada_nao_cala_o_deck() {
    let ctx = FxCtx { beat_len: 22500.0, beat_pos: 0.0 };
    let mut f = FxSlot::new(FxKind::Echo, FS as f32);
    f.set_level(1.0);
    f.set_active(true);
    for _ in 0..4800 {
        f.process([0.5, 0.5], &ctx);
    }
    f.set_kind(FxKind::Roll);
    let mut pico = 0.0f32;
    for _ in 0..48000 {
        pico = pico.max(f.process([0.5, 0.5], &ctx)[0].abs());
    }
    assert!(pico > 0.4, "o som continua saindo: {pico}");
    let fim = f.process([0.5, 0.5], &ctx)[0];
    assert!(fim.abs() > 0.4, "repetindo o que gravou, não um vazio: {fim}");
}

/// Senoide pura de `f` Hz (sem cliques), para medir quanto de cada frequência passa.
fn senoide(f: f64, secs: f64) -> Arc<Track> {
    let mut t = synthetic(secs, FS, 120.0, 1000.0);
    for (i, s) in t.data.chunks_exact_mut(2).enumerate() {
        let v = (0.3 * (2.0 * std::f64::consts::PI * f * i as f64 / FS).sin()) as f32;
        s[0] = v;
        s[1] = v;
    }
    Arc::new(t)
}

/// Quanto (em dB) uma senoide de `f` Hz sai do deck em relação ao que entrou.
fn resposta_db(f: f64, prepara: impl Fn(&mut Deck)) -> f64 {
    let mut d = Deck::new(FS);
    d.load(senoide(f, 20.0));
    d.set_fader(1.0);
    d.pos = FS;
    prepara(&mut d);
    d.play_toggle();
    render(&mut d, 48000);
    let out = render(&mut d, 48000 * 4);
    let rms = (out.iter().map(|s| (s[0] as f64).powi(2)).sum::<f64>() / out.len() as f64).sqrt();
    20.0 * (rms / (0.3 / 2f64.sqrt())).log10()
}

#[test]
fn grave_passa_inteiro() {
    // O deck não pode tirar grave: de 30 Hz para cima a senoide sai no mesmo nível em que
    // entrou, tocando normal, com o pitch mexido, com keylock e com o tom mudado.
    for f in [30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 150.0, 250.0, 1000.0] {
        let normal = resposta_db(f, |_| {});
        let pitch = resposta_db(f, |d| d.set_tempo_fader(0.5));
        assert!(normal.abs() < 0.1 && pitch.abs() < 0.1, "{f} Hz: normal {normal:+.2} dB, com pitch {pitch:+.2} dB");
        let keylock = [0.5, 1.0, -1.0].map(|v| resposta_db(f, |d| { d.keylock = true; d.set_tempo_fader(v); }));
        let tom = resposta_db(f, |d| d.key_shift = 1.0);
        assert!(keylock.iter().all(|k| k.abs() < 1.0) && tom.abs() < 1.0, "{f} Hz: keylock {keylock:+.2?} dB, tom {tom:+.2} dB");
    }
}

/// Energia (RMS) abaixo de `fc` Hz: passa-baixas de 4 polos, só para comparar entrada e saída.
fn rms_abaixo(x: &[f32], fs: f64, fc: f64) -> f64 {
    let k = (std::f64::consts::PI * fc / fs).tan();
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let a0 = 1.0 + k / q + k * k;
    let (b0, b1, a1, a2) = (k * k / a0, 2.0 * k * k / a0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0);
    let mut z = [[0.0f64; 2]; 2];
    let mut soma = 0.0;
    for &v in x {
        let mut y = v as f64;
        for s in z.iter_mut() {
            let o = b0 * y + s[0];
            s[0] = b1 * y - a1 * o + s[1];
            s[1] = b0 * y - a2 * o;
            y = o;
        }
        soma += y * y;
    }
    (soma / x.len().max(1) as f64).sqrt()
}

/// Ferramenta: `DJOS_MEDIR=<música> cargo test medir_grave_musica -- --ignored --nocapture`
/// mostra quanto grave a música tem e quanto sai pelo master (com e sem ganho automático) e
/// quanto o limitador trabalhou.
#[test]
#[ignore]
fn medir_grave_musica() {
    let Ok(arq) = std::env::var("DJOS_MEDIR") else { return };
    let t = Arc::new(crate::track::load(std::path::Path::new(&arq), true).unwrap());
    for auto in [true, false] {
        let mut r = rig();
        r.send(Cmd::AutoGain(auto));
        r.send(Cmd::Load { deck: 0, track: t.clone() });
        r.send(Cmd::Fader { deck: 0, v: 1.0 });
        r.send(Cmd::Crossfader(0.5));
        r.run(512);
        r.engine.decks[0].pos = 40.0 * t.sr;
        let p0 = r.engine.decks[0].pos as usize;
        r.send(Cmd::PlayToggle(0));
        let secs = 60;
        let mut buf = vec![0.0f32; 512 * 4];
        let mut out = Vec::new();
        let (mut lim_n, mut lim_min, mut blocos) = (0, 1.0f32, 0);
        for _ in 0..(secs * FS as usize) / 512 {
            r.engine.process(&mut buf, 4);
            out.extend(buf.chunks_exact(4).map(|f| f[0]));
            let g = r.engine.lim_master.min_gain;
            r.engine.lim_master.min_gain = 1.0;
            blocos += 1;
            if g < 0.944 { lim_n += 1; }
            lim_min = lim_min.min(g);
        }
        let n_in = ((secs as f64 * t.sr) as usize).min(t.frames - p0);
        let ent: Vec<f32> = t.data[p0 * 2..(p0 + n_in) * 2].chunks_exact(2).map(|s| s[0]).collect();
        let total = |x: &[f32]| (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
        let db = |a: f64, b: f64| 20.0 * (a / b).log10();
        let (te, ts) = (total(&ent), total(&out));
        println!("auto {auto}: volume {:.1} LUFS, ganho automático {:+.1} dB, saída/entrada total {:+.2} dB", t.loudness, r.engine.decks[0].auto_gain_db(), db(ts, te));
        for fc in [45.0, 70.0, 120.0, 250.0] {
            let (e, s) = (rms_abaixo(&ent, t.sr, fc), rms_abaixo(&out, FS, fc));
            println!("   abaixo de {fc:3.0} Hz: na música {:+.1} dB do total · na saída {:+.1} dB do total · mudou {:+.2} dB", db(e, te), db(s, ts), db(s, ts) - db(e, te));
        }
        println!("   limitador: abaixou mais de 0,5 dB em {:.0}% dos blocos; pior {:.1} dB; pico da saída {:.3}", 100.0 * lim_n as f64 / blocos as f64, 20.0 * lim_min.log10(), out.iter().fold(0.0f32, |a, v| a.max(v.abs())));
    }
}

/// Mede o tempo de cada bloco do motor tocando e depois com os decks parados (cauda de filtros e
/// efeitos indo para o silêncio). `cargo test medir_tempo_bloco -- --ignored --nocapture`
#[test]
#[ignore]
fn medir_tempo_bloco() {
    let mut r = rig();
    for d in 0..2 {
        r.send(Cmd::Load { deck: d, track: track(128.0) });
        r.send(Cmd::Fader { deck: d, v: 1.0 });
        r.send(Cmd::Eq { deck: d, band: 0, v: 0.3 });
        r.send(Cmd::Eq { deck: d, band: 2, v: 0.7 });
        r.send(Cmd::Filter { deck: d, v: 0.3 });
        r.send(Cmd::FxKind { deck: d, slot: 0, kind: FxKind::Echo });
        r.send(Cmd::FxActive { deck: d, slot: 0, on: true });
        r.send(Cmd::FxLevel { deck: d, slot: 0, v: 0.5 });
        r.send(Cmd::Play(d));
    }
    let mut buf = vec![0.0f32; 512 * 4];
    let mut medir = |r: &mut Rig, nome: &str, blocos: usize| {
        let t0 = std::time::Instant::now();
        let mut pior = 0.0f64;
        for _ in 0..blocos {
            let t = std::time::Instant::now();
            r.engine.process(&mut buf, 4);
            pior = pior.max(t.elapsed().as_secs_f64());
        }
        let media = t0.elapsed().as_secs_f64() / blocos as f64;
        println!("{nome:28} média {:6.3} ms  pior {:6.3} ms  (bloco = 10,7 ms)", media * 1e3, pior * 1e3);
    };
    medir(&mut r, "tocando", 500);
    r.send(Cmd::FxActive { deck: 0, slot: 0, on: false });
    r.send(Cmd::FxActive { deck: 1, slot: 0, on: false });
    medir(&mut r, "tocando sem efeito", 500);
    r.send(Cmd::PlayToggle(0));
    r.send(Cmd::PlayToggle(1));
    for s in 0..8 {
        medir(&mut r, &format!("parado {}-{} s", s * 10, s * 10 + 10), 940);
    }
}

/// Tempo médio por bloco (512 quadros) de cada situação do show, do jeito que o notebook velho sofre.
/// Cada item: (situação, segundos por bloco, quantas vezes pode pesar mais que tocar sem efeito).
fn tempos_do_show(r: &mut Rig) -> Vec<(&'static str, f64, f64)> {
    let mut buf = vec![0.0f32; 512 * 4];
    // Tempo de processador da thread (o trabalho do motor), não o relógio de parede: com o PC
    // ocupado (outros programas) o relógio conta a espera e o teste falhava à toa. Imitando o
    // notebook velho (lento.sh, que limita a cota do processador) vale o relógio: é ele que mostra
    // a lentidão.
    let relogio = std::env::var_os("DJOS_LENTO").is_some();
    let mut medir = |r: &mut Rig, blocos: usize| {
        let (t0, c0) = (std::time::Instant::now(), cpu_da_thread());
        for _ in 0..blocos {
            r.engine.process(&mut buf, 4);
        }
        let c = cpu_da_thread() - c0;
        (if c > 0.0 && !relogio { c } else { t0.elapsed().as_secs_f64() }) / blocos as f64
    };
    let mut res = Vec::new();
    for d in 0..2 {
        r.send(Cmd::Load { deck: d, track: track(128.0) });
        r.send(Cmd::Fader { deck: d, v: 1.0 });
        r.send(Cmd::Play(d));
    }
    medir(r, 50); // aquece
    res.push(("tocando sem efeito", medir(r, 400), 1.0));
    for d in 0..2 {
        r.send(Cmd::Eq { deck: d, band: 0, v: 0.3 });
        r.send(Cmd::Eq { deck: d, band: 2, v: 0.7 });
        r.send(Cmd::Filter { deck: d, v: 0.3 });
        r.send(Cmd::FxKind { deck: d, slot: 0, kind: if d == 0 { FxKind::Echo } else { FxKind::Reverb } });
        r.send(Cmd::FxActive { deck: d, slot: 0, on: true });
        r.send(Cmd::FxLevel { deck: d, slot: 0, v: 0.6 });
    }
    res.push(("tocando com EQ, filtro e efeito", medir(r, 400), 8.0));
    // Modo REV1 original: os 3 efeitos de cada deck ligados juntos (o pior caso: dois reverbs).
    for d in 0..2 {
        for (slot, kind) in [(1, FxKind::Reverb), (2, FxKind::Flanger)] {
            r.send(Cmd::FxKind { deck: d, slot, kind });
            r.send(Cmd::FxActive { deck: d, slot, on: true });
            r.send(Cmd::FxLevel { deck: d, slot, v: 0.6 });
        }
    }
    medir(r, 20);
    res.push(("3 efeitos por deck (modo REV1)", medir(r, 400), 16.0));
    for d in 0..2 {
        for slot in 1..3 {
            r.send(Cmd::FxActive { deck: d, slot, on: false });
        }
    }
    medir(r, 940); // cauda dos efeitos 2 e 3 some antes do keylock (medida igual à de antes)
    for d in 0..2 {
        r.send(Cmd::Keylock { deck: d, on: true });
        r.send(Cmd::Tempo { deck: d, v: 0.8 });
    }
    res.push(("keylock com pitch", medir(r, 400), 40.0));
    for d in 0..2 {
        r.send(Cmd::Keylock { deck: d, on: false });
        r.send(Cmd::FxActive { deck: d, slot: 0, on: false });
        r.send(Cmd::PlayToggle(d));
    }
    // Parado com a cauda do EQ, do filtro e dos efeitos indo para o silêncio: onde os denormais
    // aparecem (o poco do show de 13/11 vinha daqui). 80 s de som.
    medir(r, 940);
    res.push(("parado 10-80 s depois", medir(r, 6580), 4.0));
    // Keylock com pitch de novo (música do começo: a de teste tem 30 s) mais a máquina de efeitos,
    // com os dois REVERB do IGNITE: o par mais pesado com "misturar efeitos" desligado.
    for d in 0..2 {
        r.send(Cmd::Load { deck: d, track: track(128.0) });
        r.send(Cmd::Keylock { deck: d, on: true });
        r.send(Cmd::Tempo { deck: d, v: 0.8 });
        r.send(Cmd::FxActive { deck: d, slot: 0, on: true });
        r.send(Cmd::Play(d));
    }
    let mut p = super::rmx::Params::default();
    p.iso2[1] = super::rmx::Faixas { on: true, v: [0.8; 3], sub: 0.7 };
    p.alav[1] = super::rmx::Alavancas { on: true, v: [true; 3], sub: 0.7 };
    r.send(Cmd::Rmx(p));
    medir(r, 50);
    res.push(("keylock com pitch e IGNITE", medir(r, 400), 50.0));
    // Botões FX com "3, JUNTOS": keylock com pitch mais ECHO + FLANGER nos dois decks e, por fim,
    // também o REVERB.
    r.send(Cmd::Rmx(super::rmx::Params::default()));
    for d in 0..2 {
        for (slot, kind) in [(0, FxKind::Echo), (1, FxKind::Flanger), (2, FxKind::Reverb)] {
            r.send(Cmd::FxKind { deck: d, slot, kind });
            r.send(Cmd::FxLevel { deck: d, slot, v: 0.6 });
            r.send(Cmd::FxActive { deck: d, slot, on: slot < 2 });
        }
    }
    medir(r, 250);
    res.push(("keylock, ECHO + FLANGER juntos", medir(r, 300), 50.0));
    for d in 0..2 {
        r.send(Cmd::FxActive { deck: d, slot: 2, on: true });
    }
    medir(r, 20);
    res.push(("keylock, 3 efeitos juntos", medir(r, 300), 50.0));
    res
}

/// Teste de regressão do som: nenhuma situação do show pode ficar muito mais pesada que tocar
/// normal. Uma mudança no motor que volte a deixar o deck parado lento (como os denormais, que
/// deixavam 30× mais lento) ou que pese demais no keylock/efeitos quebra aqui.
#[test]
fn som_aguenta_o_show() {
    let mut r = rig();
    let t = tempos_do_show(&mut r);
    let base = t[0].1.max(1e-6);
    for (nome, s, _) in &t {
        println!("{nome:34} {:6.3} ms por bloco ({:4.1}× tocando sem efeito)", s * 1e3, s / base);
    }
    for (nome, s, limite) in t.iter().skip(1) {
        assert!(s / base < *limite, "{nome}: {:.1}× mais pesado que tocar sem efeito (limite {limite}×)", s / base);
        // O bloco tem 10,7 ms e o notebook velho é umas 5× mais lento que este PC: aqui cada
        // situação precisa caber em 1,5 ms; imitando o notebook (ferramentas/lento.sh), na metade
        // do bloco. No modo de teste sem otimização o tempo não vale.
        #[cfg(not(debug_assertions))]
        {
            let limite = if std::env::var_os("DJOS_LENTO").is_some() { 5.0 } else { 1.5 };
            assert!(s * 1e3 < limite, "{nome}: {:.2} ms por bloco (limite {limite} ms)", s * 1e3);
        }
    }
}

/// O motor liga o modo que zera números minúsculos (denormais): sem ele, deck parado com a cauda do
/// EQ, do filtro ou do eco deixava o processador antigo até 30× mais lento e o som pocava.
#[test]
fn motor_zera_denormais() {
    let mut r = rig();
    r.run(512);
    let x = std::hint::black_box(1e-30f32) * std::hint::black_box(1e-10f32);
    #[cfg(target_arch = "x86_64")]
    assert_eq!(x, 0.0, "denormal não foi zerado");
    let _ = x;
}

// ------------------------------------------------------------------ distorção no master

/// "Música" de teste para medir distorção: grave de 50 Hz e um tom de 1 kHz, com o pico em
/// `pico` (música masterizada alta fica perto de -1 dBFS). Sem o clique da batida: um grave
/// contínuo é o pior caso para o limitador (ele fica trabalhando o tempo todo).
fn dois_tons(secs: f64, pico: f32) -> Arc<Track> {
    let mut t = synthetic(secs, FS, 128.0, 0.25);
    let n = t.frames;
    for i in 0..n {
        let x = i as f64 / FS;
        let v = (0.75 * (2.0 * std::f64::consts::PI * 50.0 * x).sin() + 0.25 * (2.0 * std::f64::consts::PI * 1000.0 * x).sin()) as f32 * pico;
        t.data[2 * i] = v;
        t.data[2 * i + 1] = v;
    }
    t.loudness = crate::loudness::measure(&t.data, FS).unwrap_or(f32::NAN);
    Arc::new(t)
}

/// Amplitude da frequência `f` (Goertzel com janela de Hann).
fn amplitude(x: &[f32], f: f64) -> f64 {
    let n = x.len();
    let w = 2.0 * std::f64::consts::PI * f / FS;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        let h = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos();
        let s0 = *v as f64 * h + c * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - c * s1 * s2).sqrt() * 4.0 / n as f64
}

/// Distorção do master (dB em relação ao tom de 1 kHz): produtos de intermodulação em volta do
/// 1 kHz (o grave "sujando" o agudo, que é o que se ouve como som rachado) e harmônicas do grave.
fn distorcao(saida: &[f32]) -> f64 {
    let t = amplitude(saida, 1000.0).max(1e-12);
    let produtos = [950.0, 1050.0, 900.0, 1100.0, 850.0, 1150.0, 150.0, 250.0, 3000.0];
    let soma: f64 = produtos.iter().map(|f| amplitude(saida, *f).powi(2)).sum();
    20.0 * (soma.sqrt() / t).log10()
}

/// Toca a música nos decks pedidos com MASTER em `master` e devolve (saída do master, quanto o
/// limitador baixou no pior momento em dB, pico antes do limitador).
fn tocar_master(decks: &[usize], master: f32, reforco: bool, trim: f32, auto: bool, pico: f32) -> (Vec<f32>, f64) {
    let mut r = rig();
    r.send(Cmd::AutoGain(auto));
    r.send(Cmd::MasterBoost(reforco));
    for &d in decks {
        r.send(Cmd::Load { deck: d, track: dois_tons(6.0, pico) });
        r.send(Cmd::Fader { deck: d, v: 1.0 });
        r.send(Cmd::Trim { deck: d, v: trim });
        r.send(Cmd::Play(d));
    }
    r.send(Cmd::Crossfader(0.5));
    r.send(Cmd::MasterLevel(master));
    let mut buf = vec![0.0f32; 512 * 4];
    let mut saida = Vec::new();
    let mut pior = 1.0f32;
    for b in 0..(4 * 48000 / 512) {
        r.engine.process(&mut buf, 4);
        pior = pior.min(r.snap.lock().master_limit);
        // Mede depois de 1 s (rampas e limitador assentados).
        if b >= 48000 / 512 {
            saida.extend(buf.chunks_exact(4).map(|f| f[0]));
        }
    }
    (saida, 20.0 * (pior as f64).log10())
}

/// Diagnóstico: distorção do master em cada posição do botão MASTER, com um e com dois decks.
/// `cargo test --release medir_distorcao_master -- --ignored --nocapture`
#[test]
#[ignore]
fn medir_distorcao_master() {
    for reforco in [false, true] {
        println!("--- master {}", if reforco { "com reforço (modo antigo, +6 dB no máximo)" } else { "normal (0 dB no máximo)" });
        for (nome, decks) in [("1 deck", vec![0usize]), ("2 decks (mixando)", vec![0, 1])] {
            for auto in [false, true] {
                for master in [0.5f32, 0.75, 1.0] {
                    let (s, lim) = tocar_master(&decks, master, reforco, 0.5, auto, 0.89);
                    let pico = s.iter().fold(0.0f32, |a, v| a.max(v.abs()));
                    println!(
                        "{nome:18} ganho auto {:3} MASTER {:4.0}%  limitador {:6.1} dB  pico {:5.2} dBFS  distorção {:6.1} dB",
                        if auto { "sim" } else { "não" },
                        master * 100.0,
                        lim,
                        20.0 * (pico as f64).log10(),
                        distorcao(&s)
                    );
                }
            }
        }
    }
}

/// Uma música alta (pico -1 dBFS), TRIM no meio, MASTER no máximo: sai limpa, sem o limitador
/// apertar. Antes o máximo somava +6 dB e o limitador espremia (-5 dB, distorção de -51 dB).
#[test]
fn master_no_maximo_nao_distorce() {
    for auto in [false, true] {
        let (s, lim) = tocar_master(&[0], 1.0, false, 0.5, auto, 0.89);
        let d = distorcao(&s);
        assert!(lim > -0.1, "limitador apertou {lim:.1} dB (ganho auto {auto})");
        assert!(d < -90.0, "distorção {d:.1} dB (ganho auto {auto})");
    }
}

// ------------------------------------------------------------------ caça aos estalos

/// Música lisa (sem clique na batida): grave de 50 Hz + 220 Hz. O maior salto entre duas
/// amostras seguidas fica perto de 0,013; um estalo é um salto bem maior que isso.
fn lisa(secs: f64, f2: f64) -> Arc<Track> {
    let mut t = synthetic(secs, FS, 128.0, 0.25);
    for i in 0..t.frames {
        let x = i as f64 / FS;
        let v = (0.5 * (2.0 * std::f64::consts::PI * 50.0 * x).sin() + 0.3 * (2.0 * std::f64::consts::PI * f2 * x).sin()) as f32;
        t.data[2 * i] = v;
        t.data[2 * i + 1] = v;
    }
    Arc::new(t)
}

/// Roda um roteiro de comandos com os dois decks tocando e devolve o maior salto entre amostras
/// seguidas do master (e do fone), em múltiplos do maior salto da música sozinha.
fn maior_salto(mut roteiro: Vec<(usize, Cmd)>) -> f32 {
    let mut r = rig();
    for d in 0..2 {
        r.send(Cmd::Load { deck: d, track: lisa(30.0, if d == 0 { 220.0 } else { 330.0 }) });
        r.send(Cmd::Fader { deck: d, v: 1.0 });
        r.send(Cmd::Trim { deck: d, v: 0.35 });
        r.send(Cmd::Play(d));
    }
    r.send(Cmd::Crossfader(0.5));
    r.send(Cmd::MasterLevel(0.5));
    // Bloco curto (64 quadros), como uma folga pequena: os comandos caem no meio da música.
    let mut buf = vec![0.0f32; 64 * 4];
    let mut ant = [0.0f32; 4];
    let mut pior = 0.0f32;
    let mut base = 0.0f32;
    let total = 12 * 48000 / 64;
    roteiro.sort_by_key(|(b, _)| *b);
    let mut roteiro = roteiro.into_iter().peekable();
    for b in 0..total {
        while roteiro.peek().is_some_and(|(q, _)| *q <= b) {
            r.send(roteiro.next().unwrap().1);
        }
        r.engine.process(&mut buf, 4);
        for f in buf.chunks_exact(4) {
            for c in [0, 2] {
                let d = (f[c] - ant[c]).abs();
                // O primeiro segundo é a referência (os dois decks tocando sem mexer em nada).
                if b < 48000 / 64 {
                    if b > 4800 / 64 {
                        base = base.max(d);
                    }
                } else {
                    if c == 0 && d > 0.05 && std::env::var_os("DJOS_ONDE").is_some() {
                        println!("  ESTALO {:.4} → {:.4} em {:.5} s", ant[c], f[c], b as f64 * 64.0 / 48000.0);
                    }
                    if d > pior && std::env::var_os("DJOS_ONDE").is_some() {
                        println!("  salto {:.4} em {:.4} s (canal {c})", d, b as f64 * 64.0 / 48000.0);
                    }
                    pior = pior.max(d);
                }
            }
            ant.copy_from_slice(f);
        }
    }
    if std::env::var_os("DJOS_ONDE").is_some() {
        println!("  referência (1º segundo) {base:.4}, pior {pior:.4}");
    }
    pior / base.max(1e-6)
}

/// Mede o maior salto do som (estalo) em cada efeito e em cada comando do deck, com os dois
/// decks tocando. Devolve (nome, salto em múltiplos do da música, limite).
fn estalos() -> Vec<(String, f32, f32)> {
    let seg = |s: f64| (s * 48000.0 / 64.0) as usize;
    let so: Option<String> = std::env::var("DJOS_SO").ok();
    let mut v = Vec::new();
    for kind in FxKind::ALL {
        if so.as_ref().is_some_and(|x| *x != format!("{kind:?}")) {
            continue;
        }
        let mut rot = vec![(0, Cmd::FxKind { deck: 0, slot: 0, kind })];
        for k in 0..5 {
            let t0 = 1.3 + k as f64 * 2.1;
            rot.push((seg(t0), Cmd::FxLevel { deck: 0, slot: 0, v: 0.2 }));
            rot.push((seg(t0) + 1, Cmd::FxActive { deck: 0, slot: 0, on: true }));
            for i in 1..=10 {
                rot.push((seg(t0 + 0.08 * i as f64), Cmd::FxLevel { deck: 0, slot: 0, v: 0.2 + 0.08 * i as f32 }));
            }
            rot.push((seg(t0 + 0.9), Cmd::FxBeats { deck: 0, slot: 0, beats: if k % 2 == 0 { 0.5 } else { 1.0 } }));
            rot.push((seg(t0 + 1.37), Cmd::FxActive { deck: 0, slot: 0, on: false }));
        }
        // Ruído e esmagador (bitcrusher) são ásperos de propósito: o salto é o próprio efeito.
        let limite = if matches!(kind, FxKind::Noise | FxKind::Crush) { f32::INFINITY } else { 2.5 };
        v.push((format!("efeito {kind:?}"), maior_salto(rot), limite));
    }
    if so.is_some() {
        return v;
    }
    let deck: Vec<(&str, f32, Vec<(usize, Cmd)>)> = vec![
        ("hot cue (pular tocando)", 2.5, (0..8).flat_map(|k| [(seg(1.5 + k as f64 * 1.2), Cmd::Hotcue { deck: 0, idx: 0, down: true }), (seg(1.5 + k as f64 * 1.2) + 3, Cmd::Hotcue { deck: 0, idx: 0, down: false })]).collect()),
        ("play/pausa", 2.5, (0..10).map(|k| (seg(1.4 + k as f64 * 0.97), Cmd::PlayToggle(0))).collect()),
        ("loop liga/desliga", 2.5, (0..8).flat_map(|k| [(seg(1.5 + k as f64 * 1.2), Cmd::LoopAuto { deck: 0, beats: 1.0 }), (seg(2.1 + k as f64 * 1.2), Cmd::LoopToggle(0))]).collect()),
        ("beat jump", 2.5, (0..10).map(|k| (seg(1.4 + k as f64 * 0.97), Cmd::BeatJump { deck: 0, beats: if k % 2 == 0 { 4.0 } else { -2.0 } })).collect()),
        ("EQ grave corta e volta", 2.5, (0..10).map(|k| (seg(1.4 + k as f64 * 0.97), Cmd::Eq { deck: 0, band: 0, v: if k % 2 == 0 { 0.0 } else { 0.5 } })).collect()),
        // Pulo instantâneo de um extremo ao outro (a mão não faz isso): só não pode piorar.
        ("filtro de um lado ao outro", 15.0, (0..10).map(|k| (seg(1.4 + k as f64 * 0.97), Cmd::Filter { deck: 0, v: if k % 2 == 0 { 0.05 } else { 0.95 } })).collect()),
        ("filtro girado rápido (300 ms)", 2.5, (0..4).flat_map(|k| (0..=60).map(move |i| (seg(1.5 + k as f64 * 2.0) + i * 4, Cmd::Filter { deck: 0, v: if k % 2 == 0 { 0.05 + 0.9 * i as f32 / 60.0 } else { 0.95 - 0.9 * i as f32 / 60.0 } }))).collect()),
        ("crossfader de um lado ao outro", 2.5, (0..10).map(|k| (seg(1.4 + k as f64 * 0.97), Cmd::Crossfader(if k % 2 == 0 { 0.0 } else { 1.0 }))).collect()),
        ("CUE do fone liga/desliga", 2.5, (0..10).map(|k| (seg(1.4 + k as f64 * 0.97), Cmd::Pfl { deck: 0, on: k % 2 == 0 })).collect()),
        ("keylock liga/desliga", 2.5, (0..10).map(|k| (seg(1.4 + k as f64 * 0.97), Cmd::Keylock { deck: 0, on: k % 2 == 0 })).collect()),
    ];
    for (nome, limite, rot) in deck {
        v.push((format!("deck {nome}"), maior_salto(rot), limite));
    }
    v
}

/// Diagnóstico: o salto de cada situação. `DJOS_SO=Flanger` mede só um efeito.
/// `cargo test --release caca_estalos -- --ignored --nocapture`
#[test]
#[ignore]
fn caca_estalos() {
    for (nome, salto, _) in estalos() {
        println!("{nome:40} maior salto {salto:6.1}× o da música");
    }
}

/// Ligar/desligar/girar efeito, hot cue, loop, beat jump, CUE do fone etc. com dois decks
/// tocando não pode dar estalo (salto bem maior que o normal da música).
#[test]
fn sem_estalos_nos_efeitos_e_comandos() {
    let ruins: Vec<String> = estalos()
        .into_iter()
        .filter(|(_, salto, limite)| salto > limite)
        .map(|(nome, salto, limite)| format!("{nome}: {salto:.1}× (limite {limite}×)"))
        .collect();
    assert!(ruins.is_empty(), "estalos: {ruins:#?}");
}

// ------------------------------------------------------------------ sessão longa de mixagem

/// Sessão longa simulada: um "DJ robô" mixa dois decks por vários minutos (carrega música no deck
/// de fora, toca no fone, sobe o fader, corta o grave, efeito, filtro, passa o crossfader, hot cue,
/// loop, beat jump, keylock, pitch) enquanto outra thread trava a "tela" (segura o retrato do
/// motor por 2 s a cada 10 s, como a tela congelada). Mede estalos (salto na 2ª diferença do
/// master: a música lisa quase não tem; um estalo tem), blocos lentos e o limitador.
///
/// DJOS_MINUTOS=<n> (padrão 10)
/// `cargo test --release sessao_longa_de_mixagem -- --ignored --nocapture`
/// e imitando o notebook velho: `ferramentas/lento.sh cargo test --release ...`
#[test]
#[ignore]
fn sessao_longa_de_mixagem() {
    const BLOCO: usize = 128; // 2,7 ms: folga pequena, os comandos caem no meio da música
    let minutos: f64 = std::env::var("DJOS_MINUTOS").ok().and_then(|v| v.parse().ok()).unwrap_or(10.0);
    let (tx_cmd, rx_cmd) = rtrb::RingBuffer::new(4096);
    let (trash_tx, mut trash_rx) = rtrb::RingBuffer::<Arc<Track>>::new(64);
    let snap = Arc::new(Mutex::new(Snapshot::default()));
    let mut eng = Engine::new(FS, rx_cmd, trash_tx, snap.clone());
    let mut tx = tx_cmd;

    // "Tela travada": segura o retrato do motor por 2 s a cada 10 s.
    let parar = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let tela = {
        let (snap, parar) = (snap.clone(), parar.clone());
        std::thread::spawn(move || {
            let mut travadas = 0;
            while !parar.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(300));
                let g = snap.lock();
                std::thread::sleep(std::time::Duration::from_millis(200));
                drop(g);
                travadas += 1;
            }
            travadas
        })
    };

    // Roteiro: rodadas de 40 s, cada uma uma transição do deck "no ar" para o outro.
    let seg = |s: f64| (s * FS / BLOCO as f64) as usize;
    let mut ev: Vec<(usize, &'static str, Cmd)> = Vec::new();
    let mut rnd = 12345u64;
    let mut sorteio = move |n: u64| {
        rnd = rnd.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (rnd >> 33) % n
    };
    let efeitos: Vec<FxKind> = FxKind::ALL.into_iter().filter(|k| !matches!(k, FxKind::Noise | FxKind::Crush)).collect();
    let rodadas = (minutos * 60.0 / 40.0).ceil() as usize;
    let mut musicas: Vec<(usize, usize, Arc<Track>)> = Vec::new(); // (bloco, deck, música)
    let freq = [180.0, 220.0, 247.0, 262.0, 294.0, 330.0, 370.0, 392.0];
    musicas.push((0, 0, lisa(90.0, 220.0)));
    ev.push((1, "começo", Cmd::Fader { deck: 0, v: 1.0 }));
    ev.push((1, "começo", Cmd::Crossfader(0.0)));
    ev.push((1, "começo", Cmd::Trim { deck: 0, v: 0.35 }));
    ev.push((1, "começo", Cmd::Trim { deck: 1, v: 0.35 }));
    ev.push((1, "começo", Cmd::MasterLevel(1.0)));
    ev.push((2, "começo", Cmd::Play(0)));
    for r in 0..rodadas {
        let t = 2.0 + r as f64 * 40.0;
        let (a, b) = (r % 2, 1 - r % 2); // a no ar, b entra
        let xf_b = if b == 0 { 0.0 } else { 1.0 };
        musicas.push((seg(t), b, lisa(90.0, freq[sorteio(8) as usize])));
        ev.push((seg(t) + 1, "carregar", Cmd::Fader { deck: b, v: 0.0 }));
        ev.push((seg(t + 1.0), "CUE no fone", Cmd::Pfl { deck: b, on: true }));
        let kl = sorteio(2) == 0;
        ev.push((seg(t + 1.5), "keylock", Cmd::Keylock { deck: b, on: kl }));
        ev.push((seg(t + 1.6), "pitch", Cmd::Tempo { deck: b, v: 0.45 + 0.1 * sorteio(100) as f64 / 100.0 }));
        ev.push((seg(t + 2.0), "play no fone", Cmd::Play(b)));
        for k in 0..3 {
            let h = seg(t + 3.0 + k as f64 * 1.3);
            ev.push((h, "hot cue (fora do ar)", Cmd::Hotcue { deck: b, idx: 0, down: true }));
            ev.push((h + 4, "hot cue (fora do ar)", Cmd::Hotcue { deck: b, idx: 0, down: false }));
        }
        for i in 0..=20 {
            ev.push((seg(t + 8.0 + 0.1 * i as f64), "fader subindo", Cmd::Fader { deck: b, v: i as f32 / 20.0 }));
        }
        for i in 0..=20 {
            let x = 0.5 * i as f32 / 20.0;
            ev.push((seg(t + 10.0 + 0.05 * i as f64), "crossfader ao meio", Cmd::Crossfader(if a == 0 { x } else { 1.0 - x })));
        }
        for i in 0..=10 {
            ev.push((seg(t + 12.0 + 0.1 * i as f64), "corta o grave", Cmd::Eq { deck: a, band: 0, v: 0.5 - 0.05 * i as f32 }));
        }
        let fx = efeitos[sorteio(efeitos.len() as u64) as usize];
        ev.push((seg(t + 14.0), "efeito escolhido", Cmd::FxKind { deck: a, slot: 0, kind: fx }));
        ev.push((seg(t + 14.1), Box::leak(format!("efeito liga ({fx:?})").into_boxed_str()), Cmd::FxActive { deck: a, slot: 0, on: true }));
        for i in 0..=10 {
            ev.push((seg(t + 14.2 + 0.15 * i as f64), "força do efeito", Cmd::FxLevel { deck: a, slot: 0, v: 0.3 + 0.06 * i as f32 }));
        }
        ev.push((seg(t + 17.0), "divisão do efeito", Cmd::FxBeats { deck: a, slot: 0, beats: if sorteio(2) == 0 { 0.5 } else { 1.0 } }));
        for i in 0..=30 {
            ev.push((seg(t + 18.0 + 0.1 * i as f64), "filtro descendo", Cmd::Filter { deck: a, v: 0.5 - 0.013 * i as f32 }));
        }
        for i in 0..=30 {
            let x = 0.5 + 0.5 * i as f32 / 30.0;
            ev.push((seg(t + 21.0 + 0.1 * i as f64), "crossfader para o deck novo", Cmd::Crossfader(if a == 0 { x } else { 1.0 - x })));
        }
        ev.push((seg(t + 24.5), "crossfader para o deck novo", Cmd::Crossfader(xf_b)));
        ev.push((seg(t + 25.0), "efeito desliga", Cmd::FxActive { deck: a, slot: 0, on: false }));
        ev.push((seg(t + 25.5), "CUE do fone sai", Cmd::Pfl { deck: b, on: false }));
        ev.push((seg(t + 26.0), "para o deck que saiu", Cmd::PlayToggle(a)));
        ev.push((seg(t + 26.5), "zera o deck que saiu", Cmd::Filter { deck: a, v: 0.5 }));
        ev.push((seg(t + 26.6), "zera o deck que saiu", Cmd::Eq { deck: a, band: 0, v: 0.5 }));
        ev.push((seg(t + 26.7), "zera o deck que saiu", Cmd::Fader { deck: a, v: 0.0 }));
        // No ar: loop, sai do loop, beat jump, efeito rápido.
        ev.push((seg(t + 28.0), "loop no ar", Cmd::LoopAuto { deck: b, beats: 4.0 }));
        ev.push((seg(t + 31.0), "sai do loop", Cmd::LoopToggle(b)));
        ev.push((seg(t + 33.0), "beat jump no ar", Cmd::BeatJump { deck: b, beats: 4.0 }));
        let fx2 = efeitos[sorteio(efeitos.len() as u64) as usize];
        ev.push((seg(t + 34.0), "efeito no ar", Cmd::FxKind { deck: b, slot: 1, kind: fx2 }));
        ev.push((seg(t + 34.1), "efeito no ar", Cmd::FxLevel { deck: b, slot: 1, v: 0.6 }));
        ev.push((seg(t + 34.2), Box::leak(format!("efeito no ar ({fx2:?})").into_boxed_str()), Cmd::FxActive { deck: b, slot: 1, on: true }));
        ev.push((seg(t + 36.0), "efeito no ar desliga", Cmd::FxActive { deck: b, slot: 1, on: false }));
    }
    ev.sort_by_key(|e| e.0);
    let mut ev = ev.into_iter().peekable();
    let mut musicas = musicas.into_iter().peekable();

    let total = seg(minutos * 60.0);
    let orcamento = BLOCO as f64 / FS;
    let mut buf = vec![0.0f32; BLOCO * 4];
    let (mut x1, mut x2) = ([0.0f32; 2], [0.0f32; 2]);
    let mut rotulo = "começo";
    let mut estalos: Vec<(f32, f64, &str)> = Vec::new();
    let mut tempos: Vec<f64> = Vec::with_capacity(total);
    let mut cpus: Vec<f64> = Vec::with_capacity(total);
    let mut lentos_por: std::collections::BTreeMap<&str, usize> = Default::default();
    let (mut limitando, mut pior_lim, mut nan) = (0usize, 1.0f32, false);
    for blk in 0..total {
        while musicas.peek().is_some_and(|m| m.0 <= blk) {
            let (_, d, t) = musicas.next().unwrap();
            assert!(tx.push(Cmd::Load { deck: d, track: t }).is_ok());
        }
        while ev.peek().is_some_and(|e| e.0 <= blk) {
            let (_, r, c) = ev.next().unwrap();
            rotulo = r;
            assert!(tx.push(c).is_ok());
        }
        let (t0, c0) = (std::time::Instant::now(), cpu_da_thread());
        eng.process(&mut buf, 4);
        tempos.push(t0.elapsed().as_secs_f64());
        let c = cpu_da_thread() - c0;
        cpus.push(c);
        if c > 0.5 * orcamento {
            *lentos_por.entry(rotulo).or_default() += 1;
        }
        while trash_rx.pop().is_ok() {}
        let mut pior = 0.0f32;
        for f in buf.chunks_exact(4) {
            for c in 0..2 {
                let x = f[c];
                nan |= !x.is_finite();
                pior = pior.max((x - 2.0 * x1[c] + x2[c]).abs());
                x2[c] = x1[c];
                x1[c] = x;
            }
        }
        // 2ª diferença acima de 0,01 (um degrau de 1% do volume máximo): estalo.
        if pior > 0.01 && blk > 2 {
            estalos.push((pior, blk as f64 * orcamento, rotulo));
        }
        if let Some(s) = snap.try_lock() {
            if s.master_limit < 0.944 {
                limitando += 1;
            }
            pior_lim = pior_lim.min(s.master_limit);
        }
    }
    parar.store(true, std::sync::atomic::Ordering::Relaxed);
    let travadas = tela.join().unwrap();

    let resumo = |v: &[f64]| {
        let mut o = v.to_vec();
        o.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| o[((o.len() - 1) as f64 * q) as usize] * 1e3;
        format!(
            "médio {:.3} ms · 99% {:.3} · 99,9% {:.3} · pior {:.3} ms · acima de metade do bloco: {} · acima do bloco inteiro: {}",
            v.iter().sum::<f64>() / v.len() as f64 * 1e3,
            p(0.99),
            p(0.999),
            p(1.0),
            v.iter().filter(|&&t| t > 0.5 * orcamento).count(),
            v.iter().filter(|&&t| t > orcamento).count()
        )
    };
    println!("sessão de {minutos} min, {rodadas} transições, {} blocos de {:.2} ms; a tela travou {travadas}× (200 ms cada)", total, orcamento * 1e3);
    println!("trabalho do motor (processador da thread): {}", resumo(&cpus));
    println!("relógio de parede (inclui o PC tirando a vez do teste): {}", resumo(&tempos));
    println!("blocos de trabalho lento, pela última ação: {lentos_por:?}");
    println!(
        "limitador do master: apertou mais de 0,5 dB em {:.2}% dos blocos (no máximo {:.1} dB) · número inválido (NaN): {}",
        100.0 * limitando as f64 / total as f64,
        -20.0 * pior_lim.log10(),
        if nan { "SIM" } else { "não" }
    );
    estalos.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let mut por_acao: std::collections::BTreeMap<&str, (usize, f32)> = Default::default();
    for (v, _, r) in &estalos {
        let e = por_acao.entry(r).or_default();
        e.0 += 1;
        e.1 = e.1.max(*v);
    }
    println!("estalos (blocos com degrau acima de 0,01): {}", estalos.len());
    for (r, (n, v)) in &por_acao {
        println!("  {r:30} {n:5} bloco(s), pior degrau {v:.3}");
    }
    for (v, t, r) in estalos.iter().take(8) {
        println!("  pior: {v:.3} em {:.0}:{:04.1} ({r})", (t / 60.0).floor(), t % 60.0);
    }
}

/// Tempo de processador gasto por esta thread (s): não conta o tempo em que o sistema a tirou da vez.
fn cpu_da_thread() -> f64 {
    #[cfg(unix)]
    {
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
    }
    #[cfg(not(unix))]
    {
        0.0
    }
}

/// O pior bloco (não a média) de cada situação, com dois decks: (bloco, situação, médio, pior),
/// em segundos de processador da thread (não conta o sistema tirando a vez do teste). Os 10
/// primeiros blocos (aquecimento) ficam de fora.
fn picos(bloco: usize) -> Vec<(&'static str, f64, f64)> {
    let mut res = Vec::new();
    for (nome, kl, fx) in [("tocando", false, 0), ("efeitos", false, 1), ("trocando FX 1/2/3 (REV1)", false, 3), ("keylock com pitch", true, 0)] {
        let mut r = rig();
        for d in 0..2 {
            r.send(Cmd::Load { deck: d, track: lisa(60.0, 220.0) });
            r.send(Cmd::Fader { deck: d, v: 1.0 });
            r.send(Cmd::Keylock { deck: d, on: kl });
            if kl {
                r.send(Cmd::Tempo { deck: d, v: 0.8 });
            }
            r.send(Cmd::Play(d));
        }
        let mut buf = vec![0.0f32; bloco * 4];
        let mut v = Vec::new();
        for b in 0..(20 * 48000 / bloco) {
            // Efeito escolhido e ligado com a música tocando (no 1º segundo e a cada 4 s).
            // Modo REV1 original: com a alavanca ligada, FX 1/2/3 trocam de efeito a cada 4 s (um
            // sai deixando a cauda, o outro entra), nos dois decks no mesmo bloco.
            if fx > 0 && b % (4 * 48000 / bloco) == 48000 / bloco {
                let vez = b / (4 * 48000 / bloco);
                for d in 0..2 {
                    let k = if (vez + d) % 2 == 0 { FxKind::Echo } else { FxKind::Reverb };
                    let slot = if fx == 1 { 0 } else { vez % fx };
                    if fx > 1 {
                        r.send(Cmd::FxActive { deck: d, slot: (slot + fx - 1) % fx, on: false });
                    }
                    r.send(Cmd::FxKind { deck: d, slot, kind: k });
                    r.send(Cmd::FxActive { deck: d, slot, on: true });
                    r.send(Cmd::FxLevel { deck: d, slot, v: 0.6 });
                }
            }
            let c0 = cpu_da_thread();
            r.engine.process(&mut buf, 4);
            if b >= 10 {
                v.push(cpu_da_thread() - c0);
            }
        }
        res.push((nome, v.iter().sum::<f64>() / v.len() as f64, v.iter().cloned().fold(0.0, f64::max)));
    }
    res
}

/// Diagnóstico: o pior bloco de cada situação, por tamanho de bloco.
/// `cargo test --release picos_por_bloco -- --ignored --nocapture`
#[test]
#[ignore]
fn picos_por_bloco() {
    for bloco in [128usize, 512] {
        let orc = bloco as f64 / 48000.0;
        for (nome, media, pior) in picos(bloco) {
            println!(
                "bloco {bloco:4} ({:5.2} ms) {nome:18} médio {:.3} ms · pior {:.3} ms ({:4.0}% do bloco) · pior/médio {:5.1}×",
                orc * 1e3,
                media * 1e3,
                pior * 1e3,
                pior / orc * 100.0,
                pior / media
            );
        }
    }
}

/// Nenhuma situação pode fazer o trabalho em rajadas: com blocos de 128 (2,7 ms), o pior bloco
/// cabe com folga (40%). O keylock fazia toda a busca numa amostra a cada 1024 (pior bloco 123%
/// do bloco neste PC; no notebook velho, estalo mesmo com folga de 512) e escolher um efeito
/// zerava 1,5 MB de uma vez (96%).
#[test]
fn sem_rajadas_no_bloco() {
    #[cfg(not(debug_assertions))]
    for (nome, media, pior) in picos(128) {
        let orc = 128.0 / 48000.0;
        assert!(pior < 0.4 * orc, "{nome}: pior bloco {:.3} ms ({:.0}% do bloco; média {:.3} ms)", pior * 1e3, pior / orc * 100.0, media * 1e3);
    }
}
