//! Máquina 1 (tela RMX 1000): X-PAD ROLL → ISOLATE FX → SCENE FX → RELEASE FX.

use super::blocos::*;
use super::{Params, Tempo, CENAS};
use crate::engine::dsp::{Coefs, Smooth, StereoBiquad};
use crate::engine::plate::Plate;
use std::f32::consts::{FRAC_PI_2, PI};

pub const BPF_ECHO: usize = 0;
pub const ECHO: usize = 1;
pub const NOISE: usize = 2;
pub const SPIRAL_UP: usize = 3;
pub const REVERB_UP: usize = 4;
pub const HPF_ECHO: usize = 5;
pub const LPF_ECHO: usize = 6;
// 7 = CRUSH ECHO
pub const SPIRAL_DOWN: usize = 8;
pub const REVERB_DOWN: usize = 9;

/// Tempo do eco das cenas pelo SUB PARAMETER 1 (meio = 1/2 batida).
pub const TEMPOS: [f32; 6] = [1.0 / 16.0, 0.125, 0.25, 0.5, 0.75, 1.0];
pub fn tempo_cena(s1: f32) -> f32 {
    TEMPOS[((s1 * 5.0).round() as usize).min(5)]
}

struct CenaDsp {
    tipo: usize,
    /// Liga/desliga, knob grande, SUB 1 e SUB 2 suavizados.
    on: Smooth,
    v: Smooth,
    s1: Smooth,
    s2: Smooth,
    tempo: f32,
    eco: Eco,
    f: StereoBiquad,
    placa: Option<Box<Plate>>,
    cauda: f32,
    tom: Option<Tom>,
    seed: u32,
    held: Quadro,
    hold_n: u32,
    ctr: u32,
    sujo: bool,
}

impl CenaDsp {
    fn new(fs: f32, tipo: usize) -> Self {
        let placa = matches!(tipo, REVERB_UP | REVERB_DOWN).then(|| Box::new(Plate::new(fs)));
        Self {
            tipo,
            on: suave(0.0),
            v: suave(0.0),
            s1: suave(0.5),
            s2: suave(0.5),
            tempo: 0.5,
            eco: Eco::new(fs),
            f: StereoBiquad::default(),
            placa,
            cauda: 0.0,
            tom: matches!(tipo, SPIRAL_UP | SPIRAL_DOWN).then(|| Tom::new(fs)),
            seed: 0x9E37_79B9,
            held: [0.0; 2],
            hold_n: 0,
            ctr: 0,
            sujo: false,
        }
    }

    fn process(&mut self, x: &mut [Quadro], t: &Tempo, fs: f32) {
        let parado = quieto(&mut self.on) & quieto(&mut self.v);
        if parado && (self.on.cur * self.v.cur) < 1e-3 && !self.eco.vivo() && self.cauda < 1e-5 {
            if self.sujo {
                self.sujo = false;
                self.eco.zera();
                self.f.reset();
                self.cauda = 0.0;
                if let Some(p) = &mut self.placa {
                    p.clear();
                }
                if let Some(t) = &mut self.tom {
                    t.zera();
                }
            }
            return;
        }
        self.sujo = true;
        let tempo = self.tempo * t.batida;
        for (i, q) in x.iter_mut().enumerate() {
            let k = self.v.next() * self.on.next();
            let (a, b) = (self.s1.next(), self.s2.next());
            // Os primeiros graus do knob trazem o efeito; dali em diante ele abre.
            let g = (k * 8.0).min(1.0);
            let ajusta = self.ctr % 16 == 0;
            self.ctr = self.ctr.wrapping_add(1);
            // Balanço no ritmo (1 batida), para os SUB 2 de modulação.
            let onda = || (2.0 * PI * ((t.b0 + i as f64 / t.batida as f64).fract() as f32)).sin();
            let e = *q;
            *q = match self.tipo {
                BPF_ECHO => {
                    if ajusta {
                        self.f.set(Coefs::bandpass(fs, 250.0 * 32f32.powf(k) * 2f32.powf(onda() * b), 1.6));
                    }
                    let w = self.f.process(e);
                    let w = [w[0] * 1.6 * g, w[1] * 1.6 * g];
                    let r = self.eco.passo(w, tempo, 0.5 + 0.3 * k, 0.8, false);
                    let d = 1.0 - 0.45 * k;
                    [e[0] * d + (w[0] + r[0]) * 0.75, e[1] * d + (w[1] + r[1]) * 0.75]
                }
                ECHO => {
                    if ajusta {
                        self.f.set(Coefs::highpass(fs, 30.0 * 60f32.powf(b), 0.7071));
                    }
                    let r = self.eco.passo([e[0] * g, e[1] * g], tempo, 0.4 + 0.45 * k, 0.85, false);
                    let r = self.f.process(r);
                    let (s, c) = (k * FRAC_PI_2).sin_cos();
                    [e[0] * c + r[0] * s, e[1] * c + r[1] * s]
                }
                NOISE => {
                    if ajusta {
                        self.f.set(Coefs::bandpass(fs, 300.0 * 36f32.powf(k), 0.9));
                    }
                    let n = [ruido(&mut self.seed), ruido(&mut self.seed)];
                    let tremor = 1.0 - b * (0.5 + 0.5 * onda());
                    let amp = g * (0.25 + 0.75 * k) * a * 0.9 * tremor;
                    let w = self.f.process(n);
                    let w = [w[0] * amp, w[1] * amp];
                    let r = self.eco.passo([w[0] * 0.5, w[1] * 0.5], 0.5 * t.batida, 0.45, 0.8, false);
                    [e[0] + w[0] + r[0], e[1] + w[1] + r[1]]
                }
                SPIRAL_UP | SPIRAL_DOWN => {
                    let sobe = self.tipo == SPIRAL_UP;
                    // Girar encurta (sobe) ou estica (desce) o tempo, que desliza como fita.
                    let tm = if sobe { tempo * (1.0 - 0.8 * k) } else { tempo * (0.3 + 0.7 * k) };
                    let r = self.eco.passo([e[0] * g, e[1] * g], tm, 0.0, 1.0, true);
                    let semis = b * k * 3.0 * if sobe { 1.0 } else { -1.0 };
                    let v = match &mut self.tom {
                        Some(t) => t.passo(r, 2f32.powf(semis / 12.0)),
                        None => r,
                    };
                    // A realimentação passa pela mudança de tom: cada volta sai mais aguda ou grave.
                    let fb = 0.55 + 0.35 * k;
                    self.eco.soma([v[0] * fb, v[1] * fb]);
                    let d = 1.0 - 0.6 * k;
                    [e[0] * d + r[0] * k.sqrt(), e[1] * d + r[1] * k.sqrt()]
                }
                REVERB_UP | REVERB_DOWN => {
                    if ajusta {
                        self.f.set(if self.tipo == REVERB_UP {
                            Coefs::highpass(fs, 30.0 * 100f32.powf(b), 0.7071)
                        } else {
                            Coefs::lowpass(fs, 16000.0 * (1.0f32 / 60.0).powf(b), 0.7071)
                        });
                    }
                    let r = match &mut self.placa {
                        Some(p) => p.process((e[0] + e[1]) * 0.5 * g, 0.45 + 0.44 * (0.5 * k + 0.5 * a)),
                        None => [0.0; 2],
                    };
                    let r = self.f.process(r);
                    self.cauda = r[0].abs().max(r[1].abs()).max(self.cauda * 0.9998);
                    let d = 1.0 - 0.75 * k * k;
                    [e[0] * d + r[0] * k * 1.1, e[1] * d + r[1] * k * 1.1]
                }
                HPF_ECHO | LPF_ECHO => {
                    if ajusta {
                        let m = 2f32.powf(onda() * b);
                        self.f.set(if self.tipo == HPF_ECHO {
                            Coefs::highpass(fs, 20.0 * 250f32.powf(k) * m, 0.9)
                        } else {
                            Coefs::lowpass(fs, 18000.0 * (1.0f32 / 140.0).powf(k) * m, 0.9)
                        });
                    }
                    let w = self.f.process(e);
                    let r = self.eco.passo([w[0] * g, w[1] * g], tempo, 0.35 + 0.35 * k, 0.85, false);
                    let w = mistura(e, w, g);
                    [w[0] + r[0] * 0.6 * k, w[1] + r[1] * 0.6 * k]
                }
                _ => {
                    // CRUSH ECHO (7)
                    if self.hold_n == 0 {
                        let passos = 2f32.powf(15.0 - 11.5 * k);
                        self.held = [(e[0] * passos).round() / passos, (e[1] * passos).round() / passos];
                        self.hold_n = 1 + (k * 18.0) as u32;
                    }
                    self.hold_n -= 1;
                    if ajusta {
                        self.f.set(Coefs::lowpass(fs, 16000.0 * 0.25f32.powf(k) * 2f32.powf(onda() * b), 0.8));
                    }
                    let w = self.f.process(self.held);
                    let r = self.eco.passo([w[0] * g, w[1] * g], tempo, 0.35 + 0.35 * k, 0.8, false);
                    let w = mistura(e, w, g);
                    [w[0] + r[0] * 0.6 * k, w[1] + r[1] * 0.6 * k]
                }
            };
        }
    }
}

const ISOLATOR: usize = 0;
const CUT_ADD: usize = 1;
const TRANS_ROLL: usize = 2;
const GATE_DRIVE: usize = 3;

/// Os quatro ISOLATE FX, sobre as três faixas já separadas.
struct Iso {
    div: Divisor,
    v: [[Smooth; 3]; 4],
    on: [bool; 4],
    /// Quanto da soma das faixas sai no lugar da música (0 = música intacta).
    mix: Smooth,
    linha: [Fita; 3],
    laco: [Laco; 3],
    // CUT: acha o bumbo no grave pelo salto do volume; HPF e LPF no resto.
    bumbo: f32,
    media: f32,
    cut: [[StereoBiquad; 2]; 2],
    /// ADD: divisão de agora, a de antes e quanto falta para trocar (cruza sem estalo).
    add: [(f32, f32, f32); 3],
    porta: [Smooth; 3],
    env: [f32; 3],
    topo: [f32; 3],
    abre: [f32; 3],
    ctr: u32,
    ativo: bool,
}

impl Iso {
    fn new(fs: f32) -> Self {
        Self {
            div: Divisor::new(fs),
            v: [[suave(0.0); 3]; 4],
            on: [false; 4],
            mix: Smooth::new(0.0, 0.006),
            linha: std::array::from_fn(|_| Fita::new(fs, 1.34)),
            laco: std::array::from_fn(|_| Laco::new(fs, 1.34)),
            bumbo: 0.0,
            media: 1e-3,
            cut: Default::default(),
            add: [(1.0, 1.0, 0.0); 3],
            porta: [Smooth::new(1.0, 0.02); 3],
            env: [0.0; 3],
            topo: [1e-3; 3],
            abre: [1.0; 3],
            ctr: 0,
            ativo: false,
        }
    }

    fn process(&mut self, x: &mut [Quadro], t: &Tempo, fs: f32) {
        let mut mexe = false;
        let mut usa = [false; 4];
        for (k, u) in usa.iter_mut().enumerate() {
            for s in self.v[k].iter_mut() {
                *u |= !quieto(s) || s.cur != 0.0;
            }
            mexe |= *u;
        }
        self.mix.set(if mexe { 1.0 } else { 0.0 });
        let ligado = self.on.iter().any(|o| *o) || mexe || !quieto(&mut self.mix);
        if !ligado {
            self.ativo = false;
            return;
        }
        if !self.ativo {
            self.ativo = true;
            self.div.zera();
            self.linha.iter_mut().for_each(|l| l.zera());
            self.laco.iter_mut().for_each(|l| l.on = false);
        }
        let borda = 0.0015 * fs;
        let cai = 1.0 - 1.0 / (0.09 * fs);
        for (i, q) in x.iter_mut().enumerate() {
            let e = *q;
            let mut f = self.div.passo(e);
            for (l, b) in self.linha.iter_mut().zip(f) {
                l.grava(b);
            }
            let m = self.mix.next();
            if !mexe && m < 1e-3 {
                continue;
            }
            let fase = t.b0 + i as f64 / t.batida as f64;
            self.ctr = self.ctr.wrapping_add(1);
            if usa[ISOLATOR] {
                for (b, s) in f.iter_mut().zip(self.v[ISOLATOR].iter_mut()) {
                    let v = s.next();
                    let g = if v < 0.0 { (1.0 + v) * (1.0 + v) } else { 1.0 + v };
                    *b = [b[0] * g, b[1] * g];
                }
            }
            if usa[CUT_ADD] {
                let v: [f32; 3] = std::array::from_fn(|c| self.v[CUT_ADD][c].next());
                // Bumbo: o volume do grave agora contra a média dele.
                let a = f[0][0].abs().max(f[0][1].abs());
                self.bumbo = a.max(self.bumbo * cai);
                self.media += (self.bumbo - self.media) * (1.0 / (1.5 * fs));
                if v[0] < 0.0 {
                    let forca = ((self.bumbo / self.media.max(1e-4) - 0.5) * 1.6).clamp(0.0, 1.0);
                    let g = 1.0 + v[0] * forca;
                    f[0] = [f[0][0] * g, f[0][1] * g];
                }
                if self.ctr % 16 == 0 {
                    let hp = Coefs::highpass(fs, 100.0 * 80f32.powf((-v[1]).max(0.0)), 0.8);
                    let lp = Coefs::lowpass(fs, 18000.0 * (1.0f32 / 60.0).powf((-v[2]).max(0.0)), 0.8);
                    self.cut[0].iter_mut().for_each(|c| c.set(hp));
                    self.cut[1].iter_mut().for_each(|c| c.set(lp));
                }
                for (k, vv) in [(0, v[1]), (1, v[2])] {
                    let g = (-vv * 10.0).clamp(0.0, 1.0);
                    for b in 0..2 {
                        let w = self.cut[k][b].process(f[b + 1]);
                        f[b + 1] = mistura(f[b + 1], w, g);
                    }
                }
                // ADD: repetição da faixa por cima, mais perto quanto mais gira.
                for c in 0..3 {
                    if v[c] > 0.0 {
                        let (d, velha, falta) = &mut self.add[c];
                        let quer = divisao(v[c]);
                        if quer != *d && *falta <= 0.0 {
                            *velha = *d;
                            *d = quer;
                            *falta = 1.0;
                        }
                        let mut r = self.linha[c].le(*d * t.batida);
                        if *falta > 0.0 {
                            r = mistura(r, self.linha[c].le(*velha * t.batida), *falta);
                            *falta -= 1.0 / 768.0;
                        }
                        let g = (v[c] * 6.0).min(1.0) * (0.55 + 0.3 * v[c]);
                        f[c] = [f[c][0] + r[0] * g, f[c][1] + r[1] * g];
                    }
                }
            }
            if usa[TRANS_ROLL] {
                for c in 0..3 {
                    let v = self.v[TRANS_ROLL][c].next();
                    // TRANS: abre na primeira metade de cada divisão.
                    let aberto = v > -0.03 || (fase / divisao(-v) as f64).rem_euclid(1.0) < 0.5;
                    self.porta[c].set(if aberto { 1.0 } else { 0.0 });
                    let g = self.porta[c].next();
                    f[c] = [f[c][0] * g, f[c][1] * g];
                    // ROLL: grava a partir de quando o knob sai do meio.
                    let l = &mut self.laco[c];
                    if v > 0.03 {
                        if !l.on {
                            l.liga();
                        }
                        let r = l.passo(f[c], divisao(v) * t.batida, borda);
                        f[c] = mistura(f[c], r, ((v - 0.03) * 20.0).min(1.0));
                    } else {
                        l.on = false;
                    }
                }
            }
            if usa[GATE_DRIVE] {
                for c in 0..3 {
                    let v = self.v[GATE_DRIVE][c].next();
                    let a = f[c][0].abs().max(f[c][1].abs());
                    self.env[c] = a.max(self.env[c] * (1.0 - 1.0 / (0.03 * fs)));
                    self.topo[c] = a.max(self.topo[c] * (1.0 - 1.0 / (1.5 * fs))).max(1e-4);
                    if v < 0.0 {
                        // GATE: só passa o que está perto do pico da faixa.
                        let passa = self.env[c] > self.topo[c] * (-v) * 0.95;
                        self.abre[c] += (if passa { 1.0 } else { 0.0 } - self.abre[c]) * 0.006;
                        let g = 1.0 - (1.0 - self.abre[c]) * (-v * 10.0).min(1.0);
                        f[c] = [f[c][0] * g, f[c][1] * g];
                    } else if v > 0.0 {
                        let k = 1.0 + v * 14.0;
                        let d = [satura(f[c][0] * k) * (1.0 - 0.45 * v), satura(f[c][1] * k) * (1.0 - 0.45 * v)];
                        f[c] = mistura(f[c], d, (v * 2.5).min(1.0) * 0.85);
                    }
                }
            }
            let y = [f[0][0] + f[1][0] + f[2][0], f[0][1] + f[1][1] + f[2][1]];
            *q = mistura(e, y, m);
        }
    }
}

pub struct Um {
    fs: f32,
    p: Params,
    musica: Smooth,
    bat_fx: Smooth,
    entrada: Smooth,
    saida: Smooth,
    roll: Laco,
    roll_mix: Smooth,
    roll_tam: f32,
    iso: Iso,
    cenas: Vec<CenaDsp>,
    // RELEASE FX
    hist: Fita,
    solta: Smooth,
    solto_ha: f32,
    dist: f32,
    tipo: u8,
    pos: u8,
}

impl Um {
    pub fn new(fs: f32) -> Self {
        Self {
            fs,
            p: Params::default(),
            musica: suave(1.0),
            bat_fx: suave(1.0),
            entrada: suave(1.0),
            saida: suave(1.0),
            roll: Laco::new(fs, 2.7),
            roll_mix: Smooth::new(0.0, 0.01),
            roll_tam: 1.0,
            iso: Iso::new(fs),
            cenas: (0..CENAS).map(|t| CenaDsp::new(fs, t)).collect(),
            hist: Fita::new(fs, 5.0),
            solta: Smooth::new(0.0, 0.004),
            solto_ha: 0.0,
            dist: 0.0,
            tipo: 0,
            pos: 1,
        }
    }

    pub fn ajusta(&mut self, p: &Params) {
        self.musica.set(if p.musica1 { 1.0 } else { 0.0 });
        self.bat_fx.set(if p.bat1_fx { 1.0 } else { 0.0 });
        self.entrada.set(p.entrada.clamp(0.0, 2.0));
        self.saida.set(p.saida.clamp(0.0, 2.0));
        for (c, q) in self.cenas.iter_mut().zip(&p.cenas) {
            c.on.set(if q.on { 1.0 } else { 0.0 });
            c.v.set(q.v.clamp(0.0, 1.0));
            c.s1.set(q.s1.clamp(0.0, 1.0));
            c.s2.set(q.s2.clamp(0.0, 1.0));
            c.tempo = tempo_cena(q.s1);
        }
        for (k, q) in p.iso1.iter().enumerate() {
            self.iso.on[k] = q.on;
            for c in 0..3 {
                self.iso.v[k][c].set(if q.on { q.v[c].clamp(-1.0, 1.0) } else { 0.0 });
            }
        }
        if p.roll > 0.0 {
            if self.p.roll <= 0.0 {
                self.roll.liga();
            }
            self.roll_tam = p.roll;
        }
        self.roll_mix.set(if p.roll > 0.0 { p.roll_vol.clamp(0.0, 1.0) } else { 0.0 });
        if p.solta1_pos > 0 {
            if self.p.solta1_pos == 0 {
                self.solto_ha = 0.0;
                self.dist = 0.0;
                self.tipo = p.solta1;
            }
            self.pos = p.solta1_pos;
        }
        self.solta.set(if p.solta1_pos > 0 { 1.0 } else { 0.0 });
        self.p = *p;
    }

    /// `x` entra e sai no lugar; `bat` é a bateria do X-PAD (`tem` = tocando).
    /// Volta a trabalhar depois de dormir: esquece o som gravado antes.
    pub fn acorda(&mut self) {
        self.hist.zera();
    }

    pub fn process(&mut self, x: &mut [Quadro], bat: &[Quadro], tem: bool, t: &Tempo) {
        let n = x.len();
        let nivel = !quieto(&mut self.entrada) | (self.entrada.cur != 1.0);
        if nivel {
            for q in x.iter_mut() {
                let g = self.entrada.next();
                *q = [q[0] * g, q[1] * g];
            }
        }
        // Separa o que passa pelos efeitos do que vai direto (FX SOURCE).
        let direto = !quieto(&mut self.musica) | !quieto(&mut self.bat_fx) | (self.musica.cur != 1.0) | (tem && self.bat_fx.cur != 1.0);
        let rola = !quieto(&mut self.roll_mix) || self.roll_mix.cur != 0.0;
        let mut por_fora = [[0.0f32; 2]; 64];
        if direto || rola || tem {
            for i in 0..n {
                let mut m = x[i];
                let mut b = bat[i];
                if rola {
                    let r = self.roll.passo(m, self.roll_tam * t.batida, 0.0015 * self.fs);
                    let v = self.roll_mix.next();
                    m = [m[0] * (1.0 - v), m[1] * (1.0 - v)];
                    b = [b[0] + r[0] * v, b[1] + r[1] * v];
                }
                let (gm, gb) = (self.musica.next(), if direto { self.bat_fx.next() } else { 1.0 });
                for c in 0..2 {
                    x[i][c] = m[c] * gm + b[c] * gb;
                    por_fora[i][c] = m[c] * (1.0 - gm) + b[c] * (1.0 - gb);
                }
            }
        }
        self.iso.process(x, t, self.fs);
        for c in self.cenas.iter_mut() {
            c.process(x, t, self.fs);
        }
        self.solta_fx(x, t);
        if direto || rola || tem {
            for i in 0..n {
                x[i][0] += por_fora[i][0];
                x[i][1] += por_fora[i][1];
            }
        }
        if !quieto(&mut self.saida) || self.saida.cur != 1.0 {
            for q in x.iter_mut() {
                let g = self.saida.next();
                *q = [q[0] * g, q[1] * g];
            }
        }
    }

    fn solta_fx(&mut self, x: &mut [Quadro], t: &Tempo) {
        let usa = !quieto(&mut self.solta) || self.solta.cur != 0.0;
        if !usa {
            // Guarda sempre o que está tocando: back spin e echo usam o som de antes de soltar.
            x.iter().for_each(|q| self.hist.grava(*q));
            return;
        }
        let fs = self.fs;
        let rapido = self.pos >= 2;
        for q in x.iter_mut() {
            let m = self.solta.next();
            let y = match self.tipo {
                0 => {
                    // Vinil desligado: a leitura vai ficando para trás até parar.
                    self.hist.grava(*q);
                    let dur = t.batida * if rapido { 1.0 } else { 4.0 };
                    let vel = 1.0 - (self.solto_ha / dur).min(1.0);
                    self.dist = (self.dist + 1.0 - vel).min(self.hist.max());
                    let r = self.hist.le(self.dist);
                    let g = (vel * 5.0).min(1.0);
                    [r[0] * g, r[1] * g]
                }
                1 => eco_final(&self.hist, self.solto_ha, t.batida * 0.5, if rapido { 0.45 } else { 0.72 }, 0.002 * fs),
                _ => {
                    // Disco puxado para trás: começa a 3× e vai parando.
                    let dur = (t.batida * if rapido { 1.0 } else { 2.0 }).min(self.hist.max() / 1.6);
                    let vel = 1.0 - (self.solto_ha / dur).min(1.0);
                    self.dist = (self.dist + 3.0 * vel).min(self.hist.max());
                    let r = self.hist.le(self.dist);
                    let g = (vel * 5.0).min(1.0);
                    [r[0] * g, r[1] * g]
                }
            };
            self.solto_ha += 1.0;
            *q = mistura(*q, y, m);
        }
        if self.solta.target == 0.0 && self.solta.cur < 1e-3 {
            self.hist.zera();
        }
    }
}
