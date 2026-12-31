//! Peças de som usadas pelas duas máquinas: fita (linha de atraso), eco, laço, divisor de faixas.

use crate::engine::dsp::{Coefs, Smooth, StereoBiquad};

pub type Quadro = [f32; 2];

/// Divisões que o knob percorre nos efeitos de ritmo (da mais lenta à mais rápida).
pub const DIV: [f32; 4] = [1.0, 0.5, 0.25, 0.125];

/// Divisão escolhida pela posição do knob (0 a 1).
pub fn divisao(v: f32) -> f32 {
    DIV[((v * 4.0) as usize).min(3)]
}

/// Saturação que segura em 1 (fita, distorção).
#[inline]
pub fn satura(x: f32) -> f32 {
    let t = x.clamp(-3.0, 3.0);
    t * (27.0 + t * t) / (27.0 + 9.0 * t * t)
}

#[inline]
pub fn mistura(a: Quadro, b: Quadro, m: f32) -> Quadro {
    [a[0] + (b[0] - a[0]) * m, a[1] + (b[1] - a[1]) * m]
}

pub fn suave(v: f32) -> Smooth {
    Smooth::new(v, 0.003)
}

/// Parado no valor final? (encosta e para de andar)
#[inline]
pub fn quieto(s: &mut Smooth) -> bool {
    if (s.cur - s.target).abs() < 1e-4 {
        s.cur = s.target;
        true
    } else {
        false
    }
}

/// Linha de atraso de tamanho potência de 2. `le(0)` é a última amostra gravada; antes do que já
/// foi gravado sai silêncio, então limpar é de graça (só zera a conta).
pub struct Fita {
    buf: Vec<Quadro>,
    m: usize,
    w: usize,
    ok: usize,
}

impl Fita {
    /// Cabe pelo menos `seg` segundos.
    pub fn new(fs: f32, seg: f32) -> Self {
        let n = ((fs * seg) as usize).next_power_of_two().max(64);
        Self { buf: vec![[0.0; 2]; n], m: n - 1, w: 0, ok: 0 }
    }

    pub fn max(&self) -> f32 {
        (self.buf.len() - 4) as f32
    }

    pub fn zera(&mut self) {
        self.ok = 0;
    }

    #[inline]
    pub fn grava(&mut self, x: Quadro) {
        self.w = (self.w + 1) & self.m;
        self.buf[self.w] = x;
        if self.ok < self.buf.len() {
            self.ok += 1;
        }
    }

    #[inline]
    pub fn le_i(&self, d: usize) -> Quadro {
        if d >= self.ok {
            return [0.0; 2];
        }
        self.buf[(self.w + self.buf.len() - d) & self.m]
    }

    #[inline]
    pub fn le(&self, d: f32) -> Quadro {
        let d = d.clamp(0.0, self.max());
        let i = d as usize;
        mistura(self.le_i(i), self.le_i(i + 1), d - i as f32)
    }
}

/// Eco com realimentação. Troca de tempo sem estalo: cruza os dois tempos, ou (`fita`) desliza
/// como fita, mudando o tom no caminho.
pub struct Eco {
    f: Fita,
    t: f32,
    velho: f32,
    x: f32,
    lp: Quadro,
    hp: StereoBiquad,
    pub cauda: f32,
}

const CRUZA: f32 = 2048.0;

impl Eco {
    pub fn new(fs: f32) -> Self {
        // 1 batida a 45 BPM.
        Self { f: Fita::new(fs, 1.34), t: 0.0, velho: 0.0, x: 0.0, lp: [0.0; 2], hp: StereoBiquad::new(Coefs::highpass(fs, 90.0, 0.7071)), cauda: 0.0 }
    }

    pub fn vivo(&self) -> bool {
        self.cauda > 1e-5
    }

    pub fn zera(&mut self) {
        self.f.zera();
        self.t = 0.0;
        self.x = 0.0;
        self.lp = [0.0; 2];
        self.hp.reset();
        self.cauda = 0.0;
    }

    /// `tempo` em amostras, `fb` realimentação (0 a ~0,95), `brilho` 0 a 1.
    #[inline]
    pub fn passo(&mut self, x: Quadro, tempo: f32, fb: f32, brilho: f32, fita: bool) -> Quadro {
        let alvo = tempo.clamp(32.0, self.f.max() - 1.0);
        if self.t <= 0.0 {
            self.t = alvo;
        } else if fita {
            self.t += ((alvo - self.t) * 0.0004).clamp(-0.6, 0.6);
        } else if self.x <= 0.0 && (alvo - self.t).abs() >= 1.0 {
            self.velho = self.t;
            self.t = alvo;
            self.x = CRUZA;
        }
        let mut r = self.f.le(self.t - 1.0);
        if self.x > 0.0 {
            r = mistura(r, self.f.le(self.velho - 1.0), self.x / CRUZA);
            self.x -= 1.0;
        }
        for c in 0..2 {
            self.lp[c] += (r[c] - self.lp[c]) * brilho;
        }
        let v = self.hp.process(self.lp);
        self.f.grava([satura(x[0] + v[0] * fb), satura(x[1] + v[1] * fb)]);
        let a = r[0].abs().max(r[1].abs());
        self.cauda = if a > self.cauda { a } else { self.cauda * 0.9998 };
        r
    }
}

impl Eco {
    /// Soma na amostra que acabou de ser gravada (realimentação feita por fora).
    #[inline]
    pub fn soma(&mut self, x: Quadro) {
        let w = self.f.w;
        let q = &mut self.f.buf[w];
        *q = [satura(q[0] + x[0]), satura(q[1] + x[1])];
    }
}

/// Repetição (roll): grava a partir de quando liga e repete o pedaço, com a emenda apagada em
/// 1,5 ms para não estalar. Trocar o tamanho com ele soando entra na próxima emenda.
pub struct Laco {
    f: Fita,
    n: usize,
    ph: usize,
    len: usize,
    fim: usize,
    prox: usize,
    primeira: bool,
    pub on: bool,
}

impl Laco {
    pub fn new(fs: f32, seg: f32) -> Self {
        Self { f: Fita::new(fs, seg), n: 0, ph: 0, len: 1, fim: 1, prox: 1, primeira: true, on: false }
    }

    pub fn liga(&mut self) {
        self.f.zera();
        self.n = 0;
        self.ph = 0;
        self.len = 0;
        self.primeira = true;
        self.on = true;
    }

    #[inline]
    pub fn passo(&mut self, x: Quadro, tam: f32, borda: f32) -> Quadro {
        let max = self.f.max() as usize;
        let l = (tam as usize).clamp(64, max);
        if self.len == 0 {
            self.len = l;
            self.fim = l;
            self.prox = l;
        }
        if l != self.prox {
            self.prox = l;
            // Menor: corta no próximo múltiplo do tamanho novo; maior: espera acabar esta volta.
            self.fim = if l < self.len { ((self.ph + borda as usize + 1).div_ceil(l) * l).min(self.len) } else { self.len };
        }
        if self.n < max {
            self.f.grava(x);
            self.n += 1;
        }
        let y = self.f.le_i(self.n.saturating_sub(1 + self.ph));
        let mut e = ((self.fim - self.ph) as f32 / borda).min(1.0);
        if !self.primeira {
            e = e.min(self.ph as f32 / borda);
        }
        self.ph += 1;
        if self.ph >= self.fim {
            self.ph = 0;
            self.len = self.prox;
            self.fim = self.prox;
            self.primeira = false;
        }
        [y[0] * e, y[1] * e]
    }
}

/// Divide em grave, médio e agudo (Linkwitz-Riley de 4ª ordem). As três somadas devolvem a música
/// com o mesmo volume em todas as frequências.
pub struct Divisor {
    l: [StereoBiquad; 2],
    r: [StereoBiquad; 2],
    m: [StereoBiquad; 2],
    h: [StereoBiquad; 2],
    // Acerta a fase do grave com a segunda divisão.
    al: [StereoBiquad; 2],
    ah: [StereoBiquad; 2],
}

pub const CORTE_GRAVE: f32 = 250.0;
pub const CORTE_AGUDO: f32 = 2500.0;

impl Divisor {
    pub fn new(fs: f32) -> Self {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let lp = |f| [StereoBiquad::new(Coefs::lowpass(fs, f, q)); 2];
        let hp = |f| [StereoBiquad::new(Coefs::highpass(fs, f, q)); 2];
        Self { l: lp(CORTE_GRAVE), r: hp(CORTE_GRAVE), m: lp(CORTE_AGUDO), h: hp(CORTE_AGUDO), al: lp(CORTE_AGUDO), ah: hp(CORTE_AGUDO) }
    }

    pub fn zera(&mut self) {
        for f in [&mut self.l, &mut self.r, &mut self.m, &mut self.h, &mut self.al, &mut self.ah] {
            f.iter_mut().for_each(|b| b.reset());
        }
    }

    #[inline]
    pub fn passo(&mut self, x: Quadro) -> [Quadro; 3] {
        #[inline]
        fn dois(f: &mut [StereoBiquad; 2], x: Quadro) -> Quadro {
            let y = f[0].process(x);
            f[1].process(y)
        }
        let l0 = dois(&mut self.l, x);
        let r = dois(&mut self.r, x);
        let (a, b) = (dois(&mut self.al, l0), dois(&mut self.ah, l0));
        [[a[0] + b[0], a[1] + b[1]], dois(&mut self.m, r), dois(&mut self.h, r)]
    }
}

/// Muda o tom sem mudar o andamento, para a realimentação do SPIRAL (duas leituras cruzadas).
pub struct Tom {
    f: Fita,
    p: f32,
    g: f32,
}

impl Tom {
    pub fn new(fs: f32) -> Self {
        Self { f: Fita::new(fs, 0.08), p: 0.0, g: fs * 0.05 }
    }

    pub fn zera(&mut self) {
        self.f.zera();
    }

    #[inline]
    pub fn passo(&mut self, x: Quadro, razao: f32) -> Quadro {
        self.f.grava(x);
        self.p = (self.p + (1.0 - razao) / self.g).rem_euclid(1.0);
        let q = (self.p + 0.5).fract();
        // Triângulo: cada leitura está em silêncio quando dá a volta.
        let w = 1.0 - (2.0 * self.p - 1.0).abs();
        mistura(self.f.le(q * self.g), self.f.le(self.p * self.g), w)
    }
}

/// Repete o que tocou logo antes, sumindo aos poucos (saída dos efeitos). A fita fica parada.
/// `t` = amostras desde que soltou, `l` = tempo do eco.
#[inline]
pub fn eco_final(f: &Fita, t: f32, l: f32, queda: f32, borda: f32) -> Quadro {
    let l = l.clamp(64.0, f.max() - 1.0).floor();
    let v = (t / l).floor();
    let ph = t - v * l;
    let g = queda.powi(v as i32 + 1);
    if g < 1e-3 {
        return [0.0; 2];
    }
    let e = (ph / borda).min((l - ph) / borda).clamp(0.0, 1.0) * g;
    let y = f.le_i((l - 1.0 - ph) as usize);
    [y[0] * e, y[1] * e]
}

/// Ruído branco.
#[inline]
pub fn ruido(s: &mut u32) -> f32 {
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    (*s as f32 / u32::MAX as f32) * 2.0 - 1.0
}
