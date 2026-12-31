//! As duas máquinas de efeito (telas RMX 1000 e IGNITE), depois da soma dos decks e antes do
//! volume do master. Especificação de cada controle: `EFEITOS-RMX.md`.
//!
//! Caminho: música (master ou um deck só) + bateria → máquina 1 → máquina 2 → master.
//! Com tudo no repouso a música passa intacta (mesmos números) e sem custo.
//!
//! A tela é a dona do estado: manda `Params` inteiro a cada mudança (`Cmd::Rmx`). Aqui nada aloca.

mod bateria;
mod blocos;
mod dois;
#[cfg(test)]
mod tests;
mod um;

pub use bateria::{BatParams, BANCOS, NOMES, PASSOS};
pub use um::tempo_cena;
use bateria::Bateria;
use blocos::Quadro;

/// Efeito com um valor por faixa (LOW, MID, HI), de -1 a 1; 0 = sem efeito.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Faixas {
    pub on: bool,
    pub v: [f32; 3],
    pub sub: f32,
}

/// Efeito de alavanca: ligado ou não em cada faixa.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Alavancas {
    pub on: bool,
    pub v: [bool; 3],
    pub sub: f32,
}

/// Efeito de cena: o knob grande e os dois parâmetros (0 a 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cena {
    pub on: bool,
    pub v: f32,
    pub s1: f32,
    pub s2: f32,
}

pub const CENAS: usize = 10;

/// Tudo que as telas controlam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Onde as máquinas entram: 0 = master, 1 a 4 = só naquele deck.
    pub alvo: u8,
    /// Máquinas em uso (bit 0 e bit 1). As outras dormem e não gastam processador.
    pub usa: u8,
    pub quantize: bool,
    /// BPM batido no TAP (0 = automático, o do deck que está tocando).
    pub bpm_manual: f32,
    /// NUDGE: adianta (+) ou atrasa (-) as batidas das máquinas.
    pub ajuste: f32,
    /// Muda a cada TAP: a batida das máquinas cai na hora do toque.
    pub tap: u8,

    // ---- máquina 1 (RMX 1000)
    pub entrada: f32,
    pub saida: f32,
    pub musica1: bool,
    pub bat1_fx: bool,
    pub cenas: [Cena; CENAS],
    pub iso1: [Faixas; 4],
    /// ROLL do X-PAD: tamanho em batidas (0 = solto) e volume.
    pub roll: f32,
    pub roll_vol: f32,
    pub bat1: BatParams,
    /// RELEASE FX: 0 = vinyl brake, 1 = echo, 2 = back spin; alavanca 0 = solta, 1 lenta, 2 rápida.
    pub solta1: u8,
    pub solta1_pos: u8,

    // ---- máquina 2 (IGNITE)
    pub musica2: bool,
    pub bat2_fx: bool,
    pub iso2: [Faixas; 6],
    pub alav: [Alavancas; 6],
    /// ECHO TIME, em batidas (1/16 a 1).
    pub eco: f32,
    pub bat2: BatParams,
    /// RELEASE ECHO: 0 = solto, 1 = DRY, 2 = MUTE.
    pub solta2: u8,
}

impl Default for Params {
    fn default() -> Self {
        // Cada cena abre com os dois parâmetros num ponto que já soa bem.
        let cena = |s1: f32, s2: f32| Cena { on: false, v: 0.0, s1, s2 };
        let f = Faixas { on: false, v: [0.0; 3], sub: 0.5 };
        let a = Alavancas { on: false, v: [false; 3], sub: 0.7 };
        Self {
            alvo: 0,
            usa: 3,
            quantize: true,
            bpm_manual: 0.0,
            ajuste: 0.0,
            tap: 0,
            entrada: 1.0,
            saida: 1.0,
            musica1: true,
            bat1_fx: true,
            cenas: [
                cena(0.5, 0.0),
                cena(0.5, 0.4),
                cena(0.5, 0.0),
                cena(0.6, 0.5),
                cena(0.5, 0.4),
                cena(0.5, 0.0),
                cena(0.5, 0.0),
                cena(0.5, 0.0),
                cena(0.6, 0.5),
                cena(0.5, 0.3),
            ],
            iso1: [f; 4],
            roll: 0.0,
            roll_vol: 1.0,
            bat1: BatParams { banco: 0, ..Default::default() },
            solta1: 0,
            solta1_pos: 0,
            musica2: true,
            bat2_fx: true,
            iso2: [f; 6],
            alav: [a; 6],
            eco: 0.5,
            bat2: BatParams { banco: 1, ..Default::default() },
            solta2: 0,
        }
    }
}

/// Relógio das máquinas num bloco: posição em batidas no começo e amostras por batida.
#[derive(Clone, Copy)]
pub struct Tempo {
    pub b0: f64,
    pub batida: f32,
}

/// O que a tela mostra de volta.
#[derive(Clone, Copy, Default, Debug)]
pub struct Retrato {
    pub bpm: f32,
    /// Posição no compasso (0 a 4).
    pub fase: f32,
    pub pico_in: f32,
    pub pico_out: f32,
    /// Sons da bateria tocando agora (bits: 0-3 máquina 1, 4-7 máquina 2).
    pub tocando: u8,
    /// Sons gravados no OVERDUB (mesmos bits).
    pub gravados: u8,
}

/// Uma máquina fora de uso só dorme depois deste tempo (segundos) sem mudar nada no som: assim a
/// cauda do eco e do reverb acaba sozinha. Maior que uma volta do eco (1 batida a 40 BPM).
const CAUDA_S: u32 = 2;

pub struct Rmx {
    fs: f32,
    p: Params,
    relogio: f64,
    batida: f32,
    um: um::Um,
    dois: dois::Dois,
    bat: [Bateria; 2],
    /// Quanto de cada deck passa pelas máquinas (1 = todo). Suaviza a troca de alvo.
    pub envio: [super::dsp::Smooth; crate::shared::NUM_DECKS],
    pico: [f32; 2],
    /// Quantas amostras cada máquina ainda roda se não mudar mais nada no som (0 = dormindo).
    acordada: [u32; 2],
}

impl Rmx {
    pub fn new(fs: f64) -> Self {
        let fs = fs as f32;
        let sons = bateria::sintetizar(fs);
        Self {
            fs,
            p: Params { usa: 0, ..Default::default() },
            relogio: 0.0,
            batida: fs * 0.5,
            um: um::Um::new(fs),
            dois: dois::Dois::new(fs),
            bat: [Bateria::new(fs, sons.clone()), Bateria::new(fs, sons)],
            envio: [super::dsp::Smooth::new(1.0, 0.002); crate::shared::NUM_DECKS],
            pico: [0.0; 2],
            acordada: [0; 2],
        }
    }

    pub fn set(&mut self, p: Params) {
        // Acordando: o que ficou gravado de antes de dormir não vale mais.
        if p.usa & 1 != 0 && self.acordada[0] == 0 {
            self.um.acorda();
        }
        if p.usa & 2 != 0 && self.acordada[1] == 0 {
            self.dois.acorda();
        }
        for m in 0..2 {
            if p.usa >> m & 1 != 0 {
                self.acordada[m] = CAUDA_S * self.fs as u32;
            }
        }
        for (d, e) in self.envio.iter_mut().enumerate() {
            e.set(if p.alvo == 0 || p.alvo as usize == d + 1 { 1.0 } else { 0.0 });
        }
        self.um.ajusta(&p);
        self.dois.ajusta(&p);
        self.bat[0].ajusta(&p.bat1);
        self.bat[1].ajusta(&p.bat2);
        // No tempo batido à mão não há grade para seguir: o TAP marca a batida e o NUDGE anda o
        // relógio direto.
        if p.bpm_manual > 0.0 {
            if p.tap != self.p.tap {
                self.relogio = self.relogio.round();
            } else {
                self.relogio += (p.ajuste - self.p.ajuste) as f64;
            }
        }
        self.p = p;
    }

    /// Alvo no master: o que não é deck (sampler, celular) também passa pelas máquinas.
    pub fn alvo_master(&self) -> bool {
        self.p.alvo == 0
    }

    /// Nenhuma máquina em uso e a soma inteira passando por aqui: o motor pode pular tudo.
    pub fn dorme(&mut self) -> bool {
        self.acordada == [0; 2] && self.envio.iter_mut().all(|e| blocos::quieto(e) && e.cur == 1.0)
    }

    /// Pad tocado na tela (`maq` 0 ou 1).
    pub fn pad(&mut self, maq: usize, som: usize) {
        if let Some(b) = self.bat.get_mut(maq) {
            b.tocar(som % 4, self.relogio, self.p.quantize);
        }
    }

    /// Apaga do OVERDUB o que foi gravado com este som.
    pub fn apagar(&mut self, maq: usize, som: usize) {
        if let Some(b) = self.bat.get_mut(maq) {
            b.apagar(som % 4);
        }
    }

    /// Som próprio (do sampler do DJ OS) num pad; `None` volta ao de fábrica. Devolve o antigo.
    pub fn som(&mut self, maq: usize, som: usize, t: Option<std::sync::Arc<crate::track::Track>>) -> Option<std::sync::Arc<crate::track::Track>> {
        self.bat.get_mut(maq).and_then(|b| b.trocar(som % 4, t))
    }

    /// Anda o relógio um bloco. `grade` = (batidas, bpm) do deck que está mandando no ritmo.
    fn anda(&mut self, n: usize, grade: Option<(f64, f64)>) -> Tempo {
        let bpm = if self.p.bpm_manual > 0.0 {
            self.p.bpm_manual as f64
        } else {
            grade.map_or(self.fs as f64 * 60.0 / self.batida as f64, |g| g.1)
        };
        self.batida = (self.fs as f64 * 60.0 / bpm.clamp(40.0, 250.0)) as f32;
        let passo = n as f64 / self.batida as f64;
        if let (Some((b, _)), true) = (grade, self.p.bpm_manual <= 0.0) {
            // Segue a grade da música (só importa o lugar no compasso). Com o OVERDUB rodando, um
            // loop da música que pula batidas inteiras não mexe na sequência. Longe da grade
            // (música nova, pulo) vai direto; perto, corrige aos poucos e nunca anda para trás.
            let alvo = b + self.p.ajuste as f64;
            let erro = alvo - self.relogio;
            let unidade = if self.bat.iter().any(|b| b.gravados() != 0) { 1.0 } else { 4.0 };
            let erro = erro - (erro / unidade).round() * unidade;
            if erro.abs() > 0.2 {
                self.relogio += erro;
            } else {
                self.relogio += erro.clamp(-0.5 * passo, 0.5 * passo);
            }
        }
        let t = Tempo { b0: self.relogio, batida: self.batida };
        self.relogio += passo;
        t
    }

    /// Um bloco (até 64 amostras). `fx` é o que passa pelas máquinas e sai no próprio lugar.
    pub fn process(&mut self, fx: &mut [Quadro], grade: Option<(f64, f64)>) {
        let n = fx.len();
        let t = self.anda(n, grade);
        if self.acordada == [0; 2] {
            return;
        }
        for x in fx.iter() {
            self.pico[0] = self.pico[0].max(x[0].abs()).max(x[1].abs());
        }
        for m in 0..2 {
            if self.acordada[m] == 0 {
                continue;
            }
            let usa = self.p.usa >> m & 1 != 0;
            let mut antes = [[0.0f32; 2]; 64];
            if !usa {
                antes[..n].copy_from_slice(fx);
            }
            let mut b = [[0.0f32; 2]; 64];
            let tem = self.bat[m].process(&mut b[..n], &t, self.p.quantize);
            if m == 0 {
                self.um.process(fx, &b[..n], tem, &t);
            } else {
                self.dois.process(fx, &b[..n], tem, &t);
            }
            let mudou = || fx.iter().zip(&antes).any(|(x, a)| (x[0] - a[0]).abs() > 1e-5 || (x[1] - a[1]).abs() > 1e-5);
            self.acordada[m] = if usa || mudou() { CAUDA_S * self.fs as u32 } else { self.acordada[m].saturating_sub(n as u32) };
        }
        for x in fx.iter() {
            self.pico[1] = self.pico[1].max(x[0].abs()).max(x[1].abs());
        }
    }

    pub fn retrato(&mut self) -> Retrato {
        let r = Retrato {
            bpm: self.fs * 60.0 / self.batida,
            fase: self.relogio.rem_euclid(4.0) as f32,
            pico_in: self.pico[0],
            pico_out: self.pico[1],
            tocando: self.bat[0].tocando() | self.bat[1].tocando() << 4,
            gravados: self.bat[0].gravados() | self.bat[1].gravados() << 4,
        };
        self.pico = [0.0; 2];
        r
    }
}
