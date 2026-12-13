//! Efeitos de deck.
//!
//! Regras de comportamento (iguais para todos os efeitos):
//! - O tempo segue o BPM do deck (`beats`), inclusive o LFO de flanger, phaser e wahwah.
//! - Echo, ping pong e reverb deixam a cauda soando ao desligar: só a entrada é cortada.
//! - O knob LEVEL/DEPTH é só a força do efeito (quanto do som do efeito entra).
//! - O "corte" é a divisão de batida (`beats`): 1/16 até 16, incluindo 3/4 e 1 e meia.
//! - Todo parâmetro é suavizado para não estalar.

use super::dsp::*;
use std::f32::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FxKind {
    #[default]
    Echo,
    PingPong,
    Reverb,
    Flanger,
    Phaser,
    Wahwah,
    Noise,
    Cut,
    Roll,
    Crush,
    Brake,
    Backspin,
}

impl FxKind {
    pub const ALL: [FxKind; 12] = [
        FxKind::Echo,
        FxKind::PingPong,
        FxKind::Reverb,
        FxKind::Flanger,
        FxKind::Phaser,
        FxKind::Wahwah,
        FxKind::Noise,
        FxKind::Cut,
        FxKind::Roll,
        FxKind::Crush,
        FxKind::Brake,
        FxKind::Backspin,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FxKind::Echo => "ECHO",
            FxKind::PingPong => "PING PONG",
            FxKind::Reverb => "REVERB",
            FxKind::Flanger => "FLANGER",
            FxKind::Phaser => "PHASER",
            FxKind::Wahwah => "WAHWAH",
            FxKind::Noise => "NOISE",
            FxKind::Cut => "CUT",
            FxKind::Roll => "ROLL",
            FxKind::Crush => "CRUSH",
            FxKind::Brake => "BRAKE",
            FxKind::Backspin => "BACKSPIN",
        }
    }

    pub fn default_beats(self) -> f32 {
        match self {
            FxKind::Echo | FxKind::PingPong => 0.5,
            FxKind::Flanger | FxKind::Phaser => 4.0,
            FxKind::Wahwah => 1.0,
            FxKind::Cut => 0.25,
            FxKind::Reverb | FxKind::Noise => 1.0,
            FxKind::Roll => 0.5,
            FxKind::Crush => 1.0,
            FxKind::Brake => 2.0,
            FxKind::Backspin => 1.0,
        }
    }

    fn has_tail(self) -> bool {
        matches!(self, FxKind::Echo | FxKind::PingPong | FxKind::Reverb)
    }

    pub fn next(self, dir: i32) -> FxKind {
        let i = Self::ALL.iter().position(|k| *k == self).unwrap_or(0) as i32;
        Self::ALL[(i + dir).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

/// Tamanhos de batida disponíveis para os efeitos. Os bem curtos (1/32, 1/64) são o "eco
/// robotizado": descendo a divisão com o eco soando, as repetições ficam tão rápidas que viram um
/// zumbido afinado na voz.
pub const BEATS: [f32; 14] = [1.0 / 64.0, 1.0 / 32.0, 1.0 / 16.0, 1.0 / 8.0, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0, 8.0, 16.0, 32.0];

pub fn step_beats(b: f32, dir: i32) -> f32 {
    let i = BEATS.iter().position(|x| (x - b).abs() < 1e-6).unwrap_or(5) as i32;
    BEATS[(i + dir).clamp(0, BEATS.len() as i32 - 1) as usize]
}

pub fn beats_label(b: f32) -> String {
    if !(b > 0.0) {
        "--".into()
    } else if (b - 0.75).abs() < 1e-3 {
        "3/4".into()
    } else if b >= 1.0 && (b - b.floor() - 0.5).abs() < 1e-3 {
        format!("{} 1/2", b.floor() as i32)
    } else if b >= 1.0 {
        format!("{}", b.round() as i32)
    } else {
        format!("1/{}", (1.0 / b).round() as i32)
    }
}

/// Contexto rítmico do deck no instante atual.
pub struct FxCtx {
    /// Duração de uma batida em amostras de saída.
    pub beat_len: f32,
    /// Posição em batidas na grade da música (para sincronizar LFOs).
    pub beat_pos: f64,
}

/// Saturação suave (aproximação de tanh): segura a realimentação sem estalar.
#[inline]
fn soft(x: f32) -> f32 {
    x / (1.0 + x * x / (3.0 + x * x / 5.0))
}

/// Troca de tempo do eco: as duas leituras (tempo velho e novo) se cruzam neste tempo.
const ECHO_XFADE: f32 = 2048.0;

pub struct FxSlot {
    pub kind: FxKind,
    pub active: bool,
    pub beats: f32,
    level: Smooth,
    input: Smooth,
    tail: f32,
    fs: f32,
    ctr: u32,
    // echo / ping pong: tempo atual, tempo antigo e quanto falta da troca entre os dois
    delay: DelayLine,
    delay_time: f32,
    delay_old: f32,
    xfade: f32,
    fb_lp: [f32; 2],
    fb_hp: StereoBiquad,
    wet_hp: StereoBiquad,
    // reverb
    plate: Box<super::plate::Plate>,
    // flanger
    mod_line: DelayLine,
    /// Atraso do flanger que vale agora (amostras): anda até o do LFO sem pular quando muda a
    /// divisão de batida (o pulo do atraso estalava). Negativo = ainda não começou.
    fl_d: f32,
    // phaser
    ap: [[f32; 2]; 6],
    ph_a: f32,
    ph_fb: [f32; 2],
    // wahwah
    bp: StereoBiquad,
    // noise
    seed: u32,
    noise_hp: StereoBiquad,
    // cut
    gate: f32,
    // roll, brake, backspin: acabou de ligar, amostras desde que ligou, tamanho do roll,
    // velocidade e distância da leitura (no `delay`)
    fresh: bool,
    prog: f32,
    roll_len: f32,
    speed: f32,
    dist: f32,
    // crush: amostra segurada e quantas faltam
    held: [f32; 2],
    hold_n: u32,
}

impl FxSlot {
    pub fn new(kind: FxKind, fs: f32) -> Self {
        Self {
            kind,
            active: false,
            beats: kind.default_beats(),
            level: Smooth::new(0.0, 0.002),
            input: Smooth::new(0.0, 0.004),
            tail: 0.0,
            fs,
            ctr: 0,
            delay: DelayLine::new((fs * 4.0) as usize),
            delay_time: 0.0,
            delay_old: 0.0,
            xfade: 0.0,
            fb_lp: [0.0; 2],
            fb_hp: StereoBiquad::default(),
            wet_hp: StereoBiquad::default(),
            plate: Box::new(super::plate::Plate::new(fs)),
            mod_line: DelayLine::new((fs * 0.02) as usize),
            fl_d: -1.0,
            ap: [[0.0; 2]; 6],
            ph_a: 0.0,
            ph_fb: [0.0; 2],
            bp: StereoBiquad::default(),
            seed: 0x1234_5678,
            noise_hp: StereoBiquad::default(),
            gate: 1.0,
            fresh: false,
            prog: 0.0,
            roll_len: 0.0,
            speed: 1.0,
            dist: 1.0,
            held: [0.0; 2],
            hold_n: 0,
        }
    }

    pub fn level(&self) -> f32 {
        self.level.target
    }

    pub fn set_level(&mut self, v: f32) {
        self.level.set(v.clamp(0.0, 1.0));
    }

    pub fn set_kind(&mut self, k: FxKind) {
        if k == self.kind {
            return;
        }
        self.kind = k;
        self.beats = k.default_beats();
        self.reset_state();
        // Trocado com a alavanca já empurrada: o efeito novo começa como se ligasse agora.
        self.fresh = self.active;
    }

    pub fn set_active(&mut self, on: bool) {
        if on && !self.active && self.input.cur < 1e-4 && self.tail < 1e-5 && self.kind != FxKind::Backspin {
            // Efeito parado de vez: começa limpo, sem eco velho guardado. (O BACKSPIN não: ele
            // volta justamente pelo som guardado de antes de ligar.)
            self.reset_state();
        }
        if on && !self.active {
            self.fresh = true;
        }
        self.active = on;
        self.input.set(if on { 1.0 } else { 0.0 });
    }

    /// Indica se ainda sai som do efeito (ligado ou com cauda).
    pub fn sounding(&self) -> bool {
        // O BACKSPIN precisa do som de antes de ligar: escuta sempre que está escolhido.
        self.active || self.input.cur > 1e-4 || self.tail > 1e-5 || self.kind == FxKind::Backspin
    }

    fn reset_state(&mut self) {
        self.delay.clear();
        self.delay_time = 0.0;
        self.xfade = 0.0;
        self.fb_lp = [0.0; 2];
        self.fb_hp.reset();
        self.wet_hp.reset();
        self.plate.clear();
        self.mod_line.clear();
        self.fl_d = -1.0;
        self.ap = [[0.0; 2]; 6];
        self.ph_fb = [0.0; 2];
        self.bp.reset();
        self.noise_hp.reset();
        self.gate = 1.0;
        self.tail = 0.0;
        self.fresh = false;
        self.prog = 0.0;
        self.roll_len = 0.0;
        self.speed = 1.0;
        self.dist = 1.0;
        self.held = [0.0; 2];
        self.hold_n = 0;
    }

    #[inline]
    fn track_tail(&mut self, w: [f32; 2]) {
        let a = w[0].abs().max(w[1].abs());
        self.tail = if a > self.tail { a } else { self.tail * 0.9995 };
    }

    #[inline]
    fn lfo(&self, ctx: &FxCtx) -> f32 {
        let ph = (ctx.beat_pos / self.beats.max(1e-3) as f64).rem_euclid(1.0) as f32;
        0.5 - 0.5 * (2.0 * PI * ph).cos()
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2], ctx: &FxCtx) -> [f32; 2] {
        let lvl = self.level.next();
        let inp = self.input.next();
        if self.kind == FxKind::Backspin && !self.active && inp < 1e-4 {
            // Guarda o som de agora para o backspin poder voltar por ele.
            self.delay.write(x);
            return x;
        }
        if inp < 1e-4 && (!self.kind.has_tail() || self.tail < 1e-5) {
            return x;
        }
        self.ctr = self.ctr.wrapping_add(1);
        let update = self.ctr % 32 == 0;
        let fs = self.fs;

        match self.kind {
            // Eco (base: echo do Mixxx). O tempo é a divisão de batida; ao trocar, a leitura no
            // tempo velho cruza com a do novo em ~40 ms (sem o "fita esticando"). A força aumenta o
            // volume do eco e quantas repetições ele faz. A realimentação passa por um corte de
            // grave e de agudo (cada repetição fica um pouco mais escura, como num eco de verdade)
            // e por uma saturação suave, que segura o volume sem estalar.
            FxKind::Echo | FxKind::PingPong => {
                let max = self.delay.len() as f32 - 4.0;
                let target = (self.beats * ctx.beat_len).round().clamp(16.0, max);
                if self.delay_time <= 0.0 {
                    self.delay_time = target;
                } else if self.xfade <= 0.0 && (target - self.delay_time).abs() >= 1.0 {
                    self.delay_old = self.delay_time;
                    self.delay_time = target;
                    self.xfade = ECHO_XFADE;
                }
                let mut r = self.delay.read(self.delay_time);
                if self.xfade > 0.0 {
                    let t = self.xfade / ECHO_XFADE;
                    let o = self.delay.read(self.delay_old);
                    r = [r[0] * (1.0 - t) + o[0] * t, r[1] * (1.0 - t) + o[1] * t];
                    self.xfade -= 1.0;
                }
                if update {
                    self.fb_hp.set(Coefs::highpass(fs, 140.0, 0.7071));
                    self.wet_hp.set(Coefs::highpass(fs, 110.0, 0.7071));
                }
                // Eco curto (até 1/16 de batida): realimentação mais alta e mais brilhante, para o
                // zumbido "robô" sustentar; nos tempos normais as repetições somem mais rápido.
                let short = (1.0 - (self.delay_time / (ctx.beat_len / 16.0).max(1.0) - 1.0).clamp(0.0, 1.0)).max(0.0);
                let fbk = 0.35 + 0.35 * lvl + short * (0.15 + 0.1 * lvl);
                let lp = 0.6 + 0.3 * short;
                for c in 0..2 {
                    self.fb_lp[c] += (r[c] - self.fb_lp[c]) * lp;
                }
                let fb = self.fb_hp.process(self.fb_lp);
                let w = if self.kind == FxKind::Echo {
                    [soft(x[0] * inp + fb[0] * fbk), soft(x[1] * inp + fb[1] * fbk)]
                } else {
                    // Ping pong: a entrada vai para a esquerda e cada repetição troca de lado.
                    [soft((x[0] + x[1]) * 0.5 * inp + fb[1] * fbk), soft(fb[0] * fbk)]
                };
                self.delay.write(w);
                let g = 0.6 * lvl;
                let wet = self.wet_hp.process([r[0] * g, r[1] * g]);
                self.track_tail(wet);
                [x[0] + wet[0], x[1] + wet[1]]
            }
            // Reverb de placa (Dattorro/CAPS, como no Mixxx). A força aumenta o volume e o tamanho
            // da cauda; os graves ficam fora do reverb para não embolar o grave da música.
            FxKind::Reverb => {
                let send = lvl.powf(1.53) * inp;
                let decay = 0.89 * (0.5 + 0.35 * lvl);
                let out = self.plate.process((x[0] + x[1]) * 0.5 * send, decay);
                if update {
                    self.wet_hp.set(Coefs::highpass(fs, 160.0, 0.7071));
                }
                let wet = self.wet_hp.process([out[0] * 0.55, out[1] * 0.55]);
                self.track_tail(wet);
                [x[0] + wet[0], x[1] + wet[1]]
            }
            // Flanger (base: flanger do Mixxx). Um atraso de 0,3 a 8 ms varrendo no ritmo da
            // divisão de batida; a força é a mistura e a realimentação (o "jato"). O volume é
            // compensado para não subir com o efeito.
            FxKind::Flanger => {
                let l = self.lfo(ctx);
                let alvo = (0.0003 + 0.0077 * l) * fs;
                // Anda no máximo ~0,5 amostra por amostra (um flanger varrendo no ritmo já anda
                // menos que isso): troca de divisão vira uma varredura rápida, não um pulo.
                self.fl_d = if self.fl_d < 0.0 { alvo } else { self.fl_d + (alvo - self.fl_d).clamp(-0.5, 0.5) };
                let r = self.mod_line.read(self.fl_d);
                let regen = 0.25 + 0.45 * lvl;
                self.mod_line.write([soft(x[0] + r[0] * regen), soft(x[1] + r[1] * regen)]);
                let m = lvl * inp;
                let norm = 1.0 / (1.0 - m + 1.41253754 * m);
                [(x[0] + r[0] * m) * norm, (x[1] + r[1] * m) * norm]
            }
            FxKind::Phaser => {
                if self.ctr % 8 == 0 {
                    let f = 250.0 * 12f32.powf(self.lfo(ctx));
                    let t = (PI * f / fs).tan();
                    self.ph_a = (t - 1.0) / (t + 1.0);
                }
                let a = self.ph_a;
                let m = 0.5 * lvl * inp;
                let mut out = [0.0f32; 2];
                for ch in 0..2 {
                    let mut y = x[ch] + self.ph_fb[ch] * 0.6 * lvl;
                    for s in 0..6 {
                        let o = a * y + self.ap[s][ch];
                        self.ap[s][ch] = y - a * o;
                        y = o;
                    }
                    self.ph_fb[ch] = y;
                    out[ch] = x[ch] * (1.0 - m) + y * m;
                }
                out
            }
            FxKind::Wahwah => {
                if self.ctr % 16 == 0 {
                    let fc = 380.0 * 7.5f32.powf(self.lfo(ctx));
                    self.bp.set(Coefs::bandpass(fs, fc, 3.5));
                }
                let w = self.bp.process(x);
                let m = lvl * inp;
                [x[0] * (1.0 - m) + w[0] * 2.2 * m, x[1] * (1.0 - m) + w[1] * 2.2 * m]
            }
            FxKind::Noise => {
                let mut n = [0.0f32; 2];
                for v in n.iter_mut() {
                    self.seed ^= self.seed << 13;
                    self.seed ^= self.seed >> 17;
                    self.seed ^= self.seed << 5;
                    *v = (self.seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
                }
                if update {
                    self.noise_hp.set(Coefs::highpass(fs, 250.0 * 48f32.powf(lvl), 0.9));
                }
                let nn = self.noise_hp.process(n);
                let amp = 0.35 * lvl * lvl * inp;
                [x[0] + nn[0] * amp, x[1] + nn[1] * amp]
            }
            // Roll (beat roll): grava a divisão de batida a partir de quando ligou e repete enquanto
            // a alavanca estiver empurrada. Diminuir a divisão com ele soando encurta a repetição.
            FxKind::Roll => {
                let max = self.delay.len() as f32 - 4.0;
                let alvo = (self.beats * ctx.beat_len).clamp(64.0, max);
                if self.fresh {
                    self.fresh = false;
                    self.prog = 0.0;
                    self.roll_len = alvo;
                }
                // Emenda do pedaço repetido (o fim colado no começo): o som apaga e acende em
                // 1,5 ms em volta dela, senão cada repetição estala.
                let f = (0.0015 * fs).max(1.0);
                let y = if self.prog < self.roll_len {
                    // Gravando a primeira volta: passa o som e guarda.
                    self.delay.write(x);
                    let e = ((self.roll_len - self.prog) / f).min(1.0);
                    [x[0] * e, x[1] * e]
                } else {
                    // Repete: lê a volta anterior e grava ela de novo (fica em loop). A leitura
                    // conta a partir da última amostra gravada: `roll_len - 1` dá a volta com
                    // exatamente `roll_len` amostras (com `roll_len` a emenda andava 1 amostra
                    // por volta e saía do lugar do apagar e acender).
                    let r = self.delay.read(self.roll_len - 1.0);
                    self.delay.write(r);
                    let ph = (self.prog - self.roll_len).rem_euclid(self.roll_len);
                    let e = (ph / f).min((self.roll_len - ph) / f).clamp(0.0, 1.0);
                    // Divisão menor com ele soando: encolhe só na emenda (som apagado) e a
                    // repetição nova começa ali, com o fim do pedaço atual. No meio da repetição
                    // a emenda mudaria de lugar e estalaria a cada volta.
                    if alvo < self.roll_len - 0.5 && ph + 1.0 >= self.roll_len {
                        self.roll_len = alvo;
                        self.prog = self.roll_len - 1.0;
                    } else if self.prog >= 3.0 * self.roll_len {
                        // Mantém a conta pequena (f32 perde a precisão depois de minutos).
                        self.prog -= self.roll_len;
                    }
                    [r[0] * e, r[1] * e]
                };
                self.prog += 1.0;
                let m = lvl * inp;
                [x[0] * (1.0 - m) + y[0] * m, x[1] * (1.0 - m) + y[1] * m]
            }
            // Crush: menos bits e menos amostras (som de videogame / rádio velho). A força deixa
            // mais sujo.
            FxKind::Crush => {
                let passo = 1 + (lvl * 14.0) as u32;
                if self.hold_n == 0 {
                    let bits = 16.0 - 11.0 * lvl;
                    let q = 2f32.powf(1.0 - bits);
                    self.held = [(x[0] / q).round() * q, (x[1] / q).round() * q];
                    self.hold_n = passo;
                }
                self.hold_n -= 1;
                let m = (lvl * 4.0).min(1.0) * inp;
                [x[0] * (1.0 - m) + self.held[0] * m, x[1] * (1.0 - m) + self.held[1] * m]
            }
            // Brake: o som vai freando até parar (vinil desligado) na divisão de batida escolhida;
            // parado, fica em silêncio até soltar a alavanca.
            // Backspin: o som volta para trás rápido e vai parando (o disco puxado para trás).
            FxKind::Brake | FxKind::Backspin => {
                let max = self.delay.len() as f32 - 8.0;
                let back = self.kind == FxKind::Backspin;
                // O backspin anda ~2,5× o tempo para trás: não pode passar do som guardado.
                let dur = (self.beats * ctx.beat_len).max(256.0).min(if back { max / 2.6 } else { max * 0.9 });
                if self.fresh {
                    self.fresh = false;
                    self.prog = 0.0;
                    self.dist = 1.0;
                }
                let t = (self.prog / dur).min(1.0);
                self.speed = if back { -3.0 * (1.0 - t) } else { 1.0 - t };
                self.prog += 1.0;
                self.delay.write(x);
                self.dist = (self.dist + 1.0 - self.speed).min(max);
                let r = self.delay.read(self.dist);
                // Some aos poucos no fim (prato parando não faz barulho).
                let g = (self.speed.abs() * 4.0).min(1.0);
                let m = lvl * inp;
                [x[0] * (1.0 - m) + r[0] * g * m, x[1] * (1.0 - m) + r[1] * g * m]
            }
            FxKind::Cut => {
                let ph = (ctx.beat_pos / self.beats.max(1e-3) as f64).rem_euclid(1.0);
                let open = if ph < 0.5 { 1.0 } else { 0.0 };
                self.gate += (open - self.gate) * 0.02;
                let g = 1.0 - lvl * inp * (1.0 - self.gate);
                [x[0] * g, x[1] * g]
            }
        }
    }
}

/// Demonstração para ouvir os efeitos fora do aparelho (`dj-os --demo-efeitos <música> <pasta>`):
/// para cada efeito grava um WAV de 30 s do meio da música, 8 s sem efeito, 12 s com o efeito
/// (força 70%, divisão padrão) e 10 s desligado (a cauda). Mostra o pico de cada um: acima de
/// 0 dB a saída estouraria (o limitador do master teria que apertar).
pub fn demo(track: &crate::track::Track, dir: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let fs = track.sr as f32;
    let secs = |s: f32| (s * fs) as usize;
    let start = (track.frames / 3).min(track.frames.saturating_sub(secs(30.0)));
    let n = secs(30.0).min(track.frames - start);
    for kind in [None, Some(FxKind::Echo), Some(FxKind::PingPong), Some(FxKind::Reverb), Some(FxKind::Flanger), Some(FxKind::Roll), Some(FxKind::Crush), Some(FxKind::Brake), Some(FxKind::Backspin)] {
        let mut fx = FxSlot::new(kind.unwrap_or_default(), fs);
        fx.set_level(0.7);
        let (mut peak, mut over) = (0.0f32, 0usize);
        let mut pcm = Vec::with_capacity(n * 4);
        for i in 0..n {
            if kind.is_some() {
                if i == secs(8.0) {
                    fx.set_active(true);
                } else if i == secs(20.0) {
                    fx.set_active(false);
                }
            }
            let f = start + i;
            let x = [track.data[f * 2], track.data[f * 2 + 1]];
            let ctx = FxCtx { beat_len: (track.beat_len() as f32).max(1.0), beat_pos: track.beats_at(f as f64) };
            let y = if kind.is_some() { fx.process(x, &ctx) } else { x };
            for v in y {
                peak = peak.max(v.abs());
                over += (v.abs() > 1.0) as usize;
                pcm.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
            }
        }
        let name = kind.map_or("0-sem-efeito".to_string(), |k| k.name().to_lowercase().replace(' ', "-"));
        let mut f = std::fs::File::create(dir.join(format!("{name}.wav")))?;
        f.write_all(&crate::record::wav_header(fs as u32, pcm.len() as u32))?;
        f.write_all(&pcm)?;
        println!("{name:14} pico {:+5.1} dB, {over} amostras estourando", 20.0 * peak.max(1e-9).log10());
    }
    // Eco "robô": liga em 1/8 e vai descendo a divisão com o eco soando (1/16, 1/32, 1/64), como no
    // VirtualDJ; desliga e deixa a cauda.
    let mut fx = FxSlot::new(FxKind::Echo, fs);
    fx.set_level(0.8);
    fx.beats = 0.125;
    let mut pcm = Vec::with_capacity(n * 4);
    for i in 0..n {
        match i {
            _ if i == secs(6.0) => fx.set_active(true),
            _ if i == secs(9.0) => fx.beats = 1.0 / 16.0,
            _ if i == secs(11.5) => fx.beats = 1.0 / 32.0,
            _ if i == secs(14.0) => fx.beats = 1.0 / 64.0,
            _ if i == secs(17.0) => fx.set_active(false),
            _ => {}
        }
        let f = start + i;
        let ctx = FxCtx { beat_len: (track.beat_len() as f32).max(1.0), beat_pos: track.beats_at(f as f64) };
        for v in fx.process([track.data[f * 2], track.data[f * 2 + 1]], &ctx) {
            pcm.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    let mut f = std::fs::File::create(dir.join("echo-robo.wav"))?;
    f.write_all(&crate::record::wav_header(fs as u32, pcm.len() as u32))?;
    f.write_all(&pcm)?;
    println!("echo-robo      1/8 → 1/16 → 1/32 → 1/64 → desliga");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Diagnóstico do ROLL: mostra o estado do efeito em cada salto grande da saída.
    #[test]
    #[ignore]
    fn roll_por_dentro() {
        let fs = 48000.0f32;
        let mut fx = FxSlot::new(FxKind::Roll, fs);
        let bl = fs * 60.0 / 128.0;
        let mut ant = 0.0f32;
        for i in 0..(fs as usize * 6) {
            let t = i as f32 / fs;
            if i == (0.3 * fs) as usize {
                fx.set_level(1.0);
                fx.set_active(true);
            }
            if i == (1.2 * fs) as usize {
                fx.beats = 1.0;
            }
            if i == (1.67 * fs) as usize {
                fx.set_active(false);
            }
            if i == (2.4 * fs) as usize {
                fx.set_active(true);
            }
            if i == (3.3 * fs) as usize {
                fx.beats = 0.5;
            }
            let v = 0.5 * (2.0 * PI * 50.0 * t).sin() + 0.3 * (2.0 * PI * 220.0 * t).sin();
            let ctx = FxCtx { beat_len: bl, beat_pos: i as f64 / bl as f64 };
            let y = fx.process([v, v], &ctx)[0];
            if (y - ant).abs() > 0.05 {
                let ph = (fx.prog - fx.roll_len).rem_euclid(fx.roll_len);
                println!("{t:.5} s: {ant:.3} → {y:.3}  prog {:.0} len {:.1} ph {ph:.1} inp {:.4}", fx.prog, fx.roll_len, fx.input.cur);
            }
            ant = y;
        }
    }
}
