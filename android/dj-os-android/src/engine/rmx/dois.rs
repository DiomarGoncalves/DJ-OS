//! Máquina 2 (tela IGNITE): ISOLATE FX → LEVER FX em cada faixa → RELEASE ECHO.

use super::blocos::*;
use super::{Params, Tempo};
use crate::engine::dsp::{Coefs, Smooth, StereoBiquad};
use crate::engine::plate::Plate;

pub const TAPE: usize = 0;
pub const REVERB: usize = 1;
pub const DRIVE: usize = 2;
pub const FILTER: usize = 3;
pub const DUCKER: usize = 4;
pub const RHYTHM: usize = 5;

pub const L_ECHO: usize = 0;
pub const L_REVERB: usize = 1;
pub const JUGGLE: usize = 2;
pub const REVERSE: usize = 3;
pub const SOLO: usize = 4;
pub const STRETCH: usize = 5;

/// RHYTHM: de qual dos 16 passos do compasso vem o som de cada passo (nunca do futuro); 255 = mudo.
const M: u8 = 255;
const PADROES: [[u8; 16]; 8] = [
    // Esquerda (cortes), do mais leve ao mais picado.
    [0, 1, 2, 3, 4, 5, 6, M, 8, 9, 10, 11, 12, 13, M, M],
    [0, 1, M, 3, 4, M, 6, 7, 8, 9, M, 11, 12, M, 14, M],
    [0, M, 2, M, 4, M, 6, M, 8, M, 10, M, 12, M, 14, M],
    [0, M, M, 3, M, M, 6, M, M, 9, M, M, 12, M, 14, M],
    // Direita (repetições).
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 12, 13],
    [0, 1, 0, 1, 4, 5, 6, 7, 8, 9, 8, 9, 12, 13, 12, 13],
    [0, 0, 0, 3, 4, 4, 6, 6, 8, 8, 8, 11, 12, 12, 12, 12],
    [0, 0, 0, 0, 0, 0, 0, 0, 8, 8, 8, 8, 8, 8, 8, 8],
];

/// STRETCH: som esticado dentro do compasso, em grãos (o tom fica no lugar).
struct Estica {
    d: [f32; 2],
    p: f32,
}

pub struct Dois {
    fs: f32,
    p: Params,
    musica: Smooth,
    bat_fx: Smooth,
    div: Divisor,
    mix: Smooth,
    ativo: bool,
    iso: [[Smooth; 3]; 6],
    iso_sub: [Smooth; 6],
    alav: [[Smooth; 3]; 6],
    alav_sub: [Smooth; 6],
    fita: Eco,
    onda: f32,
    placa_iso: Box<Plate>,
    cauda_iso: f32,
    filtro: [StereoBiquad; 3],
    duck: [Smooth; 3],
    /// Faixas antes do RHYTHM e antes das alavancas.
    l_ritmo: [Fita; 3],
    l_alav: [Fita; 3],
    corte: [Smooth; 3],
    fonte: [f32; 3],
    /// Padrão do RHYTHM em cada faixa: só troca na virada do passo.
    padrao: [usize; 3],
    passo: usize,
    eco: Eco,
    placa: Box<Plate>,
    cauda: f32,
    estica: [Estica; 3],
    hist: Fita,
    solta: Smooth,
    solto_ha: f32,
    ctr: u32,
}

impl Dois {
    pub fn new(fs: f32) -> Self {
        Self {
            fs,
            p: Params::default(),
            musica: suave(1.0),
            bat_fx: suave(1.0),
            div: Divisor::new(fs),
            mix: Smooth::new(0.0, 0.006),
            ativo: false,
            iso: [[suave(0.0); 3]; 6],
            iso_sub: [suave(0.5); 6],
            alav: [[Smooth::new(0.0, 0.006); 3]; 6],
            alav_sub: [suave(0.5); 6],
            fita: Eco::new(fs),
            onda: 0.0,
            placa_iso: Box::new(Plate::new(fs)),
            cauda_iso: 0.0,
            filtro: Default::default(),
            duck: [Smooth::new(1.0, 0.012); 3],
            l_ritmo: std::array::from_fn(|_| Fita::new(fs, 2.7)),
            l_alav: std::array::from_fn(|_| Fita::new(fs, 2.7)),
            corte: [Smooth::new(1.0, 0.015); 3],
            fonte: [0.0; 3],
            padrao: [0; 3],
            passo: 99,
            eco: Eco::new(fs),
            placa: Box::new(Plate::new(fs)),
            cauda: 0.0,
            estica: std::array::from_fn(|_| Estica { d: [0.0; 2], p: 0.0 }),
            hist: Fita::new(fs, 1.34),
            solta: Smooth::new(0.0, 0.006),
            solto_ha: 0.0,
            ctr: 0,
        }
    }

    pub fn ajusta(&mut self, p: &Params) {
        self.musica.set(if p.musica2 { 1.0 } else { 0.0 });
        self.bat_fx.set(if p.bat2_fx { 1.0 } else { 0.0 });
        for (k, q) in p.iso2.iter().enumerate() {
            self.iso_sub[k].set(q.sub.clamp(0.0, 1.0));
            for c in 0..3 {
                self.iso[k][c].set(if q.on { q.v[c].clamp(-1.0, 1.0) } else { 0.0 });
            }
        }
        for (k, q) in p.alav.iter().enumerate() {
            self.alav_sub[k].set(q.sub.clamp(0.0, 1.0));
            for c in 0..3 {
                self.alav[k][c].set(if q.on && q.v[c] { 1.0 } else { 0.0 });
            }
        }
        if p.solta2 > 0 && self.p.solta2 == 0 {
            self.solto_ha = 0.0;
        }
        self.solta.set(if p.solta2 > 0 { 1.0 } else { 0.0 });
        self.p = *p;
    }

    /// Volta a trabalhar depois de dormir: esquece o som gravado antes.
    pub fn acorda(&mut self) {
        self.hist.zera();
    }

    pub fn process(&mut self, x: &mut [Quadro], bat: &[Quadro], tem: bool, t: &Tempo) {
        let n = x.len();
        let mut cru = [[0.0f32; 2]; 64];
        cru[..n].copy_from_slice(x);
        let direto = !quieto(&mut self.musica) | !quieto(&mut self.bat_fx) | (self.musica.cur != 1.0) | (tem && self.bat_fx.cur != 1.0);
        let mut por_fora = [[0.0f32; 2]; 64];
        if direto || tem {
            for i in 0..n {
                let (gm, gb) = (self.musica.next(), self.bat_fx.next());
                for c in 0..2 {
                    let (m, b) = (x[i][c], bat[i][c]);
                    x[i][c] = m * gm + b * gb;
                    por_fora[i][c] = m * (1.0 - gm) + b * (1.0 - gb);
                }
            }
        }
        self.faixas(x, t);
        self.solta_eco(x, &cru[..n], t);
        if direto || tem {
            for i in 0..n {
                x[i][0] += por_fora[i][0];
                x[i][1] += por_fora[i][1];
            }
        }
    }

    fn faixas(&mut self, x: &mut [Quadro], t: &Tempo) {
        let fs = self.fs;
        let mexe = |v: &mut [[Smooth; 3]; 6]| {
            let mut u = [false; 6];
            for (k, q) in v.iter_mut().enumerate() {
                for s in q.iter_mut() {
                    u[k] |= !quieto(s) || s.cur != 0.0;
                }
            }
            u
        };
        let ui = mexe(&mut self.iso);
        let ua = mexe(&mut self.alav);
        let algum = ui.iter().chain(&ua).any(|u| *u);
        let cauda = self.fita.vivo() || self.eco.vivo() || self.cauda > 1e-5 || self.cauda_iso > 1e-5;
        self.mix.set(if algum { 1.0 } else { 0.0 });
        let pronto = self.p.iso2.iter().any(|q| q.on) || self.p.alav.iter().any(|q| q.on);
        if !(pronto || algum || cauda || !quieto(&mut self.mix)) {
            self.ativo = false;
            return;
        }
        if !self.ativo {
            self.ativo = true;
            self.div.zera();
            for l in self.l_ritmo.iter_mut().chain(self.l_alav.iter_mut()) {
                l.zera();
            }
            self.filtro.iter_mut().for_each(|f| f.reset());
            self.fita.zera();
            self.eco.zera();
            self.placa.clear();
            self.placa_iso.clear();
        }
        // Algum efeito escolhido: as fitas guardam o som para REVERSE, JUGGLE e RHYTHM já
        // entrarem com o que tocou antes.
        let guarda_a = algum || self.p.alav.iter().any(|q| q.on);
        let guarda_r = self.p.iso2[RHYTHM].on || ui[RHYTHM];
        let eco_t = self.p.eco * t.batida;
        let passo16 = t.batida * 0.25;
        for (i, q) in x.iter_mut().enumerate() {
            let e = *q;
            let mut f = self.div.passo(e);
            self.ctr = self.ctr.wrapping_add(1);
            let ajusta = self.ctr % 16 == 0;
            let b = t.b0 + i as f64 / t.batida as f64;
            let fase = b.rem_euclid(1.0) as f32;
            let compasso = b.rem_euclid(4.0) as f32;
            let m = self.mix.next();
            let mut fora = [0.0f32; 2];

            // ---- ISOLATE FX
            if ui[TAPE] || self.fita.vivo() {
                let sub = self.iso_sub[TAPE].next();
                let mut manda = [0.0f32; 2];
                for c in 0..3 {
                    let v = self.iso[TAPE][c].next();
                    let g = if v < 0.0 { (1.0 + v) * (1.0 + v) } else { 1.0 };
                    f[c] = [f[c][0] * g, f[c][1] * g];
                    let s = v.max(0.0);
                    manda = [manda[0] + f[c][0] * s, manda[1] + f[c][1] * s];
                }
                // Fita: tempo com um balanço lento, satura e desliza ao mudar o ECHO TIME.
                self.onda = (self.onda + 0.7 / fs).fract();
                let tm = eco_t * (1.0 + 0.0015 * (2.0 * std::f32::consts::PI * self.onda).sin());
                let r = self.fita.passo([manda[0] * 1.2, manda[1] * 1.2], tm, 0.1 + 0.82 * sub, 0.45, true);
                fora = [r[0] * 0.8, r[1] * 0.8];
            }
            if ui[REVERB] || self.cauda_iso > 1e-5 {
                let sub = self.iso_sub[REVERB].next();
                let mut manda = 0.0f32;
                for c in 0..3 {
                    let v = self.iso[REVERB][c].next();
                    let g = if v < 0.0 { (1.0 + v) * (1.0 + v) } else { 1.0 };
                    f[c] = [f[c][0] * g, f[c][1] * g];
                    manda += (f[c][0] + f[c][1]) * 0.5 * v.max(0.0);
                }
                let r = self.placa_iso.process(manda, 0.35 + 0.54 * sub);
                self.cauda_iso = r[0].abs().max(r[1].abs()).max(self.cauda_iso * 0.9998);
                fora = [fora[0] + r[0] * 0.9, fora[1] + r[1] * 0.9];
            }
            if ui[DRIVE] {
                let sub = self.iso_sub[DRIVE].next();
                for c in 0..3 {
                    let v = self.iso[DRIVE][c].next();
                    if v < 0.0 {
                        let g = (1.0 + v) * (1.0 + v);
                        f[c] = [f[c][0] * g, f[c][1] * g];
                    } else {
                        // SUB: do quente (válvula) ao rasgado.
                        let k = 1.0 + v * (3.0 + 27.0 * sub);
                        let vies = 0.25 * sub * v;
                        let z = satura(vies);
                        let s = |a: f32| (satura(a * k + vies) - z) * (1.0 - 0.45 * v);
                        f[c] = mistura(f[c], [s(f[c][0]), s(f[c][1])], (v * 2.5).min(1.0) * 0.9);
                    }
                }
            }
            if ui[FILTER] {
                let q = 0.7 + 6.0 * self.iso_sub[FILTER].next().powi(2);
                for c in 0..3 {
                    let v = self.iso[FILTER][c].next();
                    let a = v.abs();
                    if ajusta {
                        let (de, ate) = match (c, v < 0.0) {
                            (0, true) => (260.0, 35.0f32),
                            (0, false) => (20.0, 260.0),
                            (1, true) => (2600.0, 220.0),
                            (1, false) => (220.0, 2600.0),
                            (_, true) => (18000.0, 2200.0),
                            _ => (2200.0, 16000.0),
                        };
                        let fc = de * (ate / de as f32).powf(a);
                        self.filtro[c].set(if v < 0.0 { Coefs::lowpass(fs, fc, q) } else { Coefs::highpass(fs, fc, q) });
                    }
                    let w = self.filtro[c].process(f[c]);
                    f[c] = mistura(f[c], w, ((a - 0.01) * 12.0).clamp(0.0, 1.0));
                }
            }
            if ui[DUCKER] {
                let curva = 0.35 * 16f32.powf(self.iso_sub[DUCKER].next());
                for c in 0..3 {
                    let v = self.iso[DUCKER][c].next();
                    // Esquerda guarda o fim da batida (some o bumbo); direita guarda o começo.
                    let env = if ajusta { Some((if v < 0.0 { fase } else { 1.0 - fase }).powf(curva)) } else { None };
                    if let Some(env) = env {
                        self.duck[c].set(1.0 - v.abs() * (1.0 - env));
                    }
                    let g = self.duck[c].next();
                    f[c] = [f[c][0] * g, f[c][1] * g];
                }
            }
            if guarda_r {
                for (l, b) in self.l_ritmo.iter_mut().zip(f) {
                    l.grava(b);
                }
                let dura = 0.25 + 0.75 * self.iso_sub[RHYTHM].next();
                let pos = compasso * 4.0;
                let (k, ph) = ((pos as usize).min(15), pos.fract());
                for c in 0..3 {
                    let v = self.iso[RHYTHM][c].next();
                    let a = v.abs();
                    if a < 0.02 {
                        continue;
                    }
                    if k != self.passo || a < 0.03 {
                        self.padrao[c] = ((a * 4.0) as usize).min(3) + if v < 0.0 { 0 } else { 4 };
                    }
                    let de = PADROES[self.padrao[c]][k];
                    let abre = de != M && ph < dura;
                    // Fecha e abre em ~1,5 ms nas emendas.
                    let borda = (ph.min(1.0 - ph) * passo16 / (0.0015 * fs)).min(1.0);
                    self.corte[c].set(if abre { 1.0 } else { 0.0 });
                    let g = self.corte[c].next();
                    if de != M {
                        self.fonte[c] = (k - de as usize) as f32 * passo16;
                    }
                    let repete = self.fonte[c] > 0.5;
                    let r = self.l_ritmo[c].le(self.fonte[c]);
                    let g = if repete { g * borda } else { g };
                    f[c] = mistura(f[c], [r[0] * g, r[1] * g], ((a - 0.02) * 20.0).min(1.0));
                }
                self.passo = k;
            }

            // ---- LEVER FX
            if guarda_a {
                for (l, b) in self.l_alav.iter_mut().zip(f) {
                    l.grava(b);
                }
            }
            if ua[JUGGLE] {
                let mx = self.alav_sub[JUGGLE].next();
                for c in 0..3 {
                    let g = self.alav[JUGGLE][c].next() * mx;
                    if g > 0.0 {
                        f[c] = mistura(f[c], self.l_alav[c].le(t.batida * 0.5), g);
                    }
                }
            }
            if ua[REVERSE] {
                let mx = self.alav_sub[REVERSE].next();
                let am = fase * t.batida;
                let borda = (am.min(t.batida - am) / (0.002 * fs)).clamp(0.0, 1.0);
                for c in 0..3 {
                    let g = self.alav[REVERSE][c].next() * mx;
                    if g > 0.0 {
                        // Lê a batida anterior do fim para o começo.
                        let r = self.l_alav[c].le(2.0 * am);
                        f[c] = mistura(f[c], [r[0] * borda, r[1] * borda], g);
                    }
                }
            }
            if ua[STRETCH] {
                let vel = 0.95 - 0.8 * self.alav_sub[STRETCH].next();
                let g_len = 0.06 * fs;
                let atraso = compasso * t.batida * (1.0 - vel);
                for c in 0..3 {
                    let g = self.alav[STRETCH][c].next();
                    if g <= 0.0 {
                        continue;
                    }
                    let es = &mut self.estica[c];
                    let antes = es.p;
                    es.p = (es.p + 1.0 / g_len).fract();
                    // Cada grão pega a posição nova quando está em silêncio.
                    if es.p < antes {
                        es.d[0] = atraso;
                    }
                    if antes < 0.5 && es.p >= 0.5 {
                        es.d[1] = atraso;
                    }
                    let w = 1.0 - (2.0 * es.p - 1.0).abs();
                    let r = mistura(self.l_alav[c].le(es.d[1]), self.l_alav[c].le(es.d[0]), w);
                    f[c] = mistura(f[c], r, g);
                }
            }
            if ua[L_ECHO] || ua[SOLO] || self.eco.vivo() {
                let (mx, sub) = (self.alav_sub[L_ECHO].next(), self.alav_sub[SOLO].next());
                let mut manda = [0.0f32; 2];
                for c in 0..3 {
                    let g = self.alav[L_ECHO][c].next() * mx;
                    manda = [manda[0] + f[c][0] * g, manda[1] + f[c][1] * g];
                }
                if ua[SOLO] {
                    let s: [f32; 3] = std::array::from_fn(|c| self.alav[SOLO][c].next());
                    let algum = s[0].max(s[1]).max(s[2]);
                    for c in 0..3 {
                        // As faixas que não estão no SOLO calam e viram eco (SUB).
                        let cala = algum * (1.0 - s[c]);
                        manda = [manda[0] + f[c][0] * cala * sub * 0.6, manda[1] + f[c][1] * cala * sub * 0.6];
                        f[c] = [f[c][0] * (1.0 - cala), f[c][1] * (1.0 - cala)];
                    }
                }
                let r = self.eco.passo(manda, eco_t, 0.55, 0.9, false);
                fora = [fora[0] + r[0] * 0.9, fora[1] + r[1] * 0.9];
            }
            if ua[L_REVERB] || self.cauda > 1e-5 {
                let mx = self.alav_sub[L_REVERB].next();
                let mut manda = 0.0f32;
                for c in 0..3 {
                    let g = self.alav[L_REVERB][c].next() * mx;
                    manda += (f[c][0] + f[c][1]) * 0.5 * g;
                    f[c] = [f[c][0] * (1.0 - 0.4 * g), f[c][1] * (1.0 - 0.4 * g)];
                }
                let r = self.placa.process(manda, 0.8);
                self.cauda = r[0].abs().max(r[1].abs()).max(self.cauda * 0.9998);
                fora = [fora[0] + r[0], fora[1] + r[1]];
            }
            let y = [f[0][0] + f[1][0] + f[2][0], f[0][1] + f[1][1] + f[2][1]];
            let y = mistura(e, y, m);
            *q = [y[0] + fora[0], y[1] + fora[1]];
        }
    }

    fn solta_eco(&mut self, x: &mut [Quadro], cru: &[Quadro], t: &Tempo) {
        if quieto(&mut self.solta) && self.solta.cur == 0.0 {
            x.iter().for_each(|q| self.hist.grava(*q));
            return;
        }
        let dry = self.p.solta2 == 1;
        for (q, c) in x.iter_mut().zip(cru) {
            let m = self.solta.next();
            let mut y = eco_final(&self.hist, self.solto_ha, self.p.eco * t.batida, 0.66, 0.002 * self.fs);
            self.solto_ha += 1.0;
            if dry {
                y = [y[0] * 0.8 + c[0], y[1] * 0.8 + c[1]];
            }
            *q = mistura(*q, y, m);
        }
        if self.solta.target == 0.0 && self.solta.cur < 1e-3 {
            self.hist.zera();
        }
    }
}
