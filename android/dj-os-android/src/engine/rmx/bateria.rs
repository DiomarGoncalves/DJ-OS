//! Bateria das máquinas (X-PAD da 1, SAMPLER da 2): quatro sons, repetição no ritmo, OVERDUB de 4
//! batidas e o COLOR FX. Os sons de fábrica são feitos aqui, por conta (nada gravado de ninguém).

use super::blocos::*;
use super::Tempo;
use crate::engine::dsp::{Coefs, Smooth, StereoBiquad};
use crate::engine::plate::Plate;
use crate::track::Track;
use std::f32::consts::PI;
use std::sync::Arc;

/// Tamanhos do SAMPLE ROLL, em batidas, na ordem dos botões (5 em cima, 5 embaixo).
pub const PASSOS: [f32; 10] = [0.125, 0.25, 0.5, 1.0, 2.0, 1.0 / 6.0, 1.0 / 3.0, 2.0 / 3.0, 0.75, 4.0];

pub const BANCOS: [&str; 4] = ["CLÁSSICA", "PRATOS", "GRAVE", "PERCUSSÃO"];
pub const NOMES: [[&str; 4]; 4] = [
    ["KICK", "SNARE", "CLAP", "HI HAT"],
    ["RIDE", "SNARE", "CLAP", "OPEN HAT"],
    ["KICK LONGO", "SNARE SECA", "COWBELL", "HAT CURTO"],
    ["TOM", "RIM", "SHAKER", "CONGA"],
];

pub const COR_ECHO: u8 = 0;
pub const COR_SPACE: u8 = 1;
pub const COR_FILTER: u8 = 2;
pub const COR_PITCH: u8 = 3;
pub const COR_DECAY: u8 = 4;
pub const COR_SWING: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatParams {
    pub banco: u8,
    /// Som que o roll repete.
    pub sel: u8,
    /// Botões de roll apertados (bits, na ordem de `PASSOS`).
    pub rolls: u16,
    pub overdub: bool,
    pub mudo: [bool; 4],
    pub volume: f32,
    /// Tom, de -1 a +1 oitava.
    pub tom: f32,
    pub cor: u8,
    pub cor_v: f32,
    /// ECHO TIME para o COLOR FX, em batidas.
    pub eco: f32,
}

impl Default for BatParams {
    fn default() -> Self {
        Self { banco: 0, sel: 0, rolls: 0, overdub: false, mudo: [false; 4], volume: 0.8, tom: 0.0, cor: COR_FILTER, cor_v: 0.0, eco: 0.5 }
    }
}

pub type Sons = Arc<Vec<Vec<f32>>>;

#[derive(Clone, Copy, Default)]
struct Voz {
    on: bool,
    som: u8,
    banco: u8,
    proprio: bool,
    pos: f64,
    vel: f32,
    decai: f32,
    /// Apagando (o mesmo som tocou de novo).
    sai: bool,
    fim: f32,
}

#[derive(Clone, Copy, Default)]
struct Evento {
    pos: f64,
    som: u8,
    vel: f32,
    /// Acertado para a frente na batida: já tocou agora, pula a primeira volta.
    pula: bool,
}

const EVENTOS: usize = 160;
const VOZES: usize = 12;

pub struct Bateria {
    fs: f32,
    p: BatParams,
    sons: Sons,
    proprios: [Option<Arc<Track>>; 4],
    vozes: [Voz; VOZES],
    ev: [Evento; EVENTOS],
    n_ev: usize,
    ate: f64,
    roll_ini: f64,
    roll_novo: bool,
    cor: Smooth,
    vol: Smooth,
    eco: Eco,
    tom_eco: StereoBiquad,
    placa: Box<Plate>,
    placa_cauda: f32,
    filtro: StereoBiquad,
    ctr: u32,
}

impl Bateria {
    pub fn new(fs: f32, sons: Sons) -> Self {
        Self {
            fs,
            p: BatParams::default(),
            sons,
            proprios: Default::default(),
            vozes: [Voz::default(); VOZES],
            ev: [Evento::default(); EVENTOS],
            n_ev: 0,
            ate: 0.0,
            roll_ini: 0.0,
            roll_novo: false,
            cor: suave(0.0),
            vol: suave(0.8),
            eco: Eco::new(fs),
            tom_eco: StereoBiquad::default(),
            placa: Box::new(Plate::new(fs)),
            placa_cauda: 0.0,
            filtro: StereoBiquad::default(),
            ctr: 0,
        }
    }

    pub fn ajusta(&mut self, p: &BatParams) {
        if p.rolls != 0 && self.p.rolls == 0 {
            self.roll_novo = true;
        }
        if !p.overdub {
            self.n_ev = 0;
        }
        self.cor.set(p.cor_v.clamp(-1.0, 1.0));
        self.vol.set(p.volume.clamp(0.0, 1.0) * 0.9);
        self.p = *p;
    }

    pub fn trocar(&mut self, som: usize, t: Option<Arc<Track>>) -> Option<Arc<Track>> {
        // A voz que usa o som antigo para junto (a memória dele vai embora).
        self.vozes.iter_mut().filter(|v| v.proprio && v.som as usize == som).for_each(|v| v.on = false);
        std::mem::replace(&mut self.proprios[som], t)
    }

    pub fn tocando(&self) -> u8 {
        self.vozes.iter().filter(|v| v.on && !v.sai).fold(0, |a, v| a | 1 << v.som)
    }

    pub fn gravados(&self) -> u8 {
        self.ev[..self.n_ev].iter().fold(0, |a, e| a | 1 << e.som)
    }

    pub fn apagar(&mut self, som: usize) {
        let mut k = 0;
        for i in 0..self.n_ev {
            if self.ev[i].som as usize != som {
                self.ev[k] = self.ev[i];
                k += 1;
            }
        }
        self.n_ev = k;
    }

    fn dispara(&mut self, som: usize, vel: f32) {
        for v in self.vozes.iter_mut().filter(|v| v.on && v.som as usize == som) {
            v.sai = true;
        }
        let i = self.vozes.iter().position(|v| !v.on).unwrap_or(0);
        self.vozes[i] = Voz { on: true, som: som as u8, banco: self.p.banco.min(3), proprio: self.proprios[som].is_some(), pos: 0.0, vel, decai: 1.0, sai: false, fim: 1.0 };
    }

    fn grava(&mut self, som: usize, vel: f32, pos: f64, pula: bool) {
        let pos = pos.rem_euclid(4.0);
        // Segurando o roll por mais de um compasso: não empilha o mesmo toque.
        if self.ev[..self.n_ev].iter().any(|e| e.som as usize == som && (e.pos - pos).abs() < 0.02) {
            return;
        }
        if self.n_ev < EVENTOS {
            self.ev[self.n_ev] = Evento { pos, som: som as u8, vel, pula };
            self.n_ev += 1;
        }
    }

    /// Pad na hora (o som sai já; no OVERDUB, com QUANTIZE, a gravação cai no 1/4 de batida).
    pub fn tocar(&mut self, som: usize, agora: f64, quantize: bool) {
        self.dispara(som, 1.0);
        if self.p.overdub {
            let pos = if quantize { (agora * 4.0).round() / 4.0 } else { agora };
            self.grava(som, 1.0, pos, pos >= agora);
        }
    }

    fn sequencia(&mut self, t: &Tempo, n: usize, quantize: bool) {
        let c1 = t.b0 + n as f64 / t.batida as f64;
        if (t.b0 - self.ate).abs() > 0.05 {
            self.ate = t.b0;
        }
        let c0 = self.ate;
        self.ate = c1.max(c0);
        let dentro = |x: f64| x >= c0 && x < c1;
        for i in 0..self.n_ev {
            let e = self.ev[i];
            let quando = e.pos + 4.0 * ((c0 - e.pos) / 4.0).ceil();
            if dentro(quando) {
                if e.pula {
                    self.ev[i].pula = false;
                } else if !self.p.mudo[e.som as usize] {
                    self.dispara(e.som as usize, e.vel);
                }
            }
        }
        if self.p.rolls == 0 {
            self.roll_novo = false;
            return;
        }
        if self.roll_novo {
            self.roll_novo = false;
            self.roll_ini = if quantize { 0.0 } else { c0 };
        }
        let (mut menor, mut quantos) = (f32::MAX, 0);
        for (i, d) in PASSOS.iter().enumerate() {
            if self.p.rolls >> i & 1 == 1 {
                menor = menor.min(*d);
                quantos += 1;
            }
        }
        let d = menor as f64;
        let balanco = if self.p.cor == COR_SWING { self.p.cor_v as f64 * 0.33 } else { 0.0 };
        let k0 = ((c0 - self.roll_ini) / d).floor() as i64 - 1;
        for k in k0..k0 + 5 {
            let q = self.roll_ini + d * (k as f64 + if k.rem_euclid(2) == 1 { balanco } else { 0.0 });
            if !dentro(q) {
                continue;
            }
            // GROOVE ROLL: com mais de um botão, o toque que cai na divisão maior sai mais forte.
            let forte = quantos == 1
                || PASSOS.iter().enumerate().any(|(i, m)| {
                    let m = *m as f64;
                    self.p.rolls >> i & 1 == 1 && m > d + 1e-4 && {
                        let r = (k as f64 * d / m).rem_euclid(1.0);
                        r.min(1.0 - r) < 0.01
                    }
                });
            let vel = if forte { 1.0 } else { 0.5 };
            let som = self.p.sel as usize % 4;
            self.dispara(som, vel);
            if self.p.overdub {
                self.grava(som, vel, q, false);
            }
        }
    }

    /// Enche `y` com a bateria. Devolve se saiu algum som.
    pub fn process(&mut self, y: &mut [Quadro], t: &Tempo, quantize: bool) -> bool {
        self.sequencia(t, y.len(), quantize);
        let toca = self.vozes.iter().any(|v| v.on);
        if !toca && !self.eco.vivo() && self.placa_cauda < 1e-5 {
            return false;
        }
        let fs = self.fs;
        let cor_v = self.p.cor_v;
        let semi = self.p.tom + if self.p.cor == COR_PITCH { cor_v } else { 0.0 };
        let vel = 2f64.powf(semi as f64);
        // DECAY: para a esquerda encurta; para a direita sustenta o fim do som.
        let k = match (self.p.cor == COR_DECAY, cor_v) {
            (true, v) if v < -0.02 => (-1.0 / (fs * 0.5 * 0.03f32.powf(-v))).exp(),
            (true, v) if v > 0.02 => (v * 6.0 / fs).exp(),
            _ => 1.0,
        };
        for v in self.vozes.iter_mut().filter(|v| v.on) {
            let sons = &self.sons[v.banco as usize * 4 + v.som as usize];
            let trilha = if v.proprio { self.proprios[v.som as usize].as_deref() } else { None };
            for q in y.iter_mut() {
                let (s, acabou, passo) = match trilha {
                    Some(t) => {
                        let (l, r) = t.sample(v.pos);
                        ([l, r], v.pos >= t.frames as f64, t.sr / fs as f64)
                    }
                    None => {
                        let i = v.pos as usize;
                        if i + 1 >= sons.len() {
                            ([0.0; 2], true, 1.0)
                        } else {
                            let f = (v.pos - i as f64) as f32;
                            let a = sons[i] + (sons[i + 1] - sons[i]) * f;
                            ([a, a], false, 1.0)
                        }
                    }
                };
                if acabou || v.fim <= 0.0 {
                    v.on = false;
                    break;
                }
                if v.sai {
                    v.fim -= 1.0 / (0.004 * fs);
                }
                let g = v.vel * v.decai * v.fim.max(0.0);
                v.decai = (v.decai * k).min(5.0);
                q[0] += s[0] * g;
                q[1] += s[1] * g;
                v.pos += vel * passo;
            }
        }
        for q in y.iter_mut() {
            let c = self.cor.next();
            let vol = self.vol.next();
            let mut s = [q[0] * vol, q[1] * vol];
            let ajusta = self.ctr % 16 == 0;
            self.ctr = self.ctr.wrapping_add(1);
            let a = c.abs();
            if self.p.cor == COR_FILTER && a > 0.02 {
                if ajusta {
                    self.filtro.set(if c < 0.0 { Coefs::lowpass(fs, 18000.0 * (1.0f32 / 120.0).powf(a), 1.2) } else { Coefs::highpass(fs, 20.0 * 400f32.powf(a), 1.2) });
                }
                let f = self.filtro.process(s);
                s = mistura(s, f, ((a - 0.02) * 12.0).min(1.0));
            }
            let manda = |k: u8| if self.p.cor == k && a > 0.02 { a } else { 0.0 };
            let (me, mr) = (manda(COR_ECHO), manda(COR_SPACE));
            if me > 0.0 || self.eco.vivo() {
                let r = self.eco.passo([s[0] * me, s[1] * me], self.p.eco * t.batida, 0.35 + 0.5 * me, 0.85, false);
                if ajusta {
                    self.tom_eco.set(if c < 0.0 { Coefs::lowpass(fs, 1400.0, 0.7) } else { Coefs::highpass(fs, 900.0, 0.7) });
                }
                let r = self.tom_eco.process(r);
                s = [s[0] + r[0] * 0.9, s[1] + r[1] * 0.9];
            }
            if mr > 0.0 || self.placa_cauda > 1e-5 {
                let r = self.placa.process((s[0] + s[1]) * 0.5 * mr, 0.5 + 0.38 * mr);
                self.placa_cauda = r[0].abs().max(r[1].abs()).max(self.placa_cauda * 0.9998);
                s = [s[0] + r[0], s[1] + r[1]];
            }
            *q = s;
        }
        true
    }
}

/// Faz os 16 sons de fábrica (4 bancos de 4), na ordem de `NOMES`.
pub fn sintetizar(fs: f32) -> Sons {
    let mut seed = 0xC0FF_EE11u32;
    let mut som = |seg: f32, f: &mut dyn FnMut(f32, f32) -> f32| -> Vec<f32> {
        let n = (seg * fs) as usize;
        let mut v: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / fs;
                let r = ruido(&mut seed);
                // Começo e fim sem degrau.
                f(t, r) * (t / 0.0004).min(1.0) * ((seg - t) / 0.01).clamp(0.0, 1.0)
            })
            .collect();
        let pico = v.iter().fold(1e-6f32, |a, x| a.max(x.abs()));
        v.iter_mut().for_each(|x| *x *= 0.85 / pico);
        v
    };
    // Bumbo e tons: senoide que desce de `f1` para `f0`.
    let grave = |f0: f32, f1: f32, cai: f32, dura: f32, bate: f32| {
        let mut fase = 0.0f32;
        move |t: f32, r: f32| {
            let f = f0 + (f1 - f0) * (-t / cai).exp();
            fase += f / fs;
            satura((2.0 * PI * fase).sin() * 1.6) * (-t / dura).exp() + r * bate * (-t / 0.003).exp()
        }
    };
    let caixa = |tom: f32, corpo: f32, chiado: f32| {
        let mut hp = 0.0f32;
        move |t: f32, r: f32| {
            hp += (r - hp) * 0.25;
            let s = (2.0 * PI * tom * t).sin() + 0.6 * (2.0 * PI * tom * 1.78 * t).sin();
            s * 0.6 * (-t / corpo).exp() + (r - hp) * 0.9 * (-t / chiado).exp()
        }
    };
    // Metal: seis ondas quadradas desafinadas, só o agudo.
    let metal = |base: f32, dura: f32, ar: f32| {
        let (mut a, mut b) = (0.0f32, 0.0f32);
        move |t: f32, r: f32| {
            let m: f32 = [2.0, 3.0, 4.16, 5.43, 6.79, 8.21].iter().map(|k| if (base * k * t).fract() < 0.5 { 1.0 } else { -1.0 }).sum::<f32>() / 6.0;
            let x = m * (1.0 - ar) + r * ar;
            a += (x - a) * 0.6;
            let y = x - a;
            b += (y - b) * 0.6;
            (y - b) * (-t / dura).exp()
        }
    };
    let palma = || {
        let (mut l, mut h) = (0.0f32, 0.0f32);
        move |t: f32, r: f32| {
            l += (r - l) * 0.28;
            h += (l - h) * 0.09;
            let batidas = [0.0f32, 0.011, 0.022].iter().map(|d| if t >= *d { (-(t - d) / 0.004).exp() } else { 0.0 }).fold(0.0f32, f32::max);
            let resto = if t >= 0.03 { (-(t - 0.03) / 0.09).exp() } else { 0.0 };
            (l - h) * batidas.max(resto)
        }
    };
    let sino = |t: f32, _r: f32| {
        let q = |f: f32| if (f * t).fract() < 0.5 { 1.0 } else { -1.0 };
        (q(540.0) + q(800.0)) * (0.6 * (-t / 0.02).exp() + 0.4 * (-t / 0.12).exp())
    };
    let rim = |t: f32, r: f32| ((2.0 * PI * 1700.0 * t).sin() + (2.0 * PI * 480.0 * t).sin() + r * 0.4) * (-t / 0.012).exp();
    let chocalho = || {
        let mut l = 0.0f32;
        move |t: f32, r: f32| {
            l += (r - l) * 0.5;
            (r - l) * (t / 0.02).min(1.0) * (-t / 0.045).exp()
        }
    };
    Arc::new(vec![
        som(0.45, &mut grave(48.0, 210.0, 0.022, 0.16, 0.5)),
        som(0.30, &mut caixa(185.0, 0.05, 0.09)),
        som(0.40, &mut palma()),
        som(0.12, &mut metal(420.0, 0.022, 0.35)),
        som(1.40, &mut metal(395.0, 0.42, 0.12)),
        som(0.30, &mut caixa(185.0, 0.05, 0.09)),
        som(0.40, &mut palma()),
        som(0.55, &mut metal(420.0, 0.17, 0.35)),
        som(1.10, &mut grave(43.0, 120.0, 0.035, 0.42, 0.2)),
        som(0.20, &mut caixa(230.0, 0.03, 0.045)),
        som(0.40, &mut { sino }),
        som(0.06, &mut metal(470.0, 0.010, 0.3)),
        som(0.50, &mut grave(92.0, 180.0, 0.05, 0.18, 0.1)),
        som(0.08, &mut { rim }),
        som(0.18, &mut chocalho()),
        som(0.35, &mut grave(210.0, 330.0, 0.02, 0.10, 0.15)),
    ])
}
