//! Telas das duas máquinas de efeito: RMX 1000 e IGNITE (botões na barra de cima).
//! O que cada controle faz está em `EFEITOS-RMX.md`; o som, em `engine/rmx`.
//!
//! Vários dedos ao mesmo tempo: o egui só entende um, então `Dedos` lê os toques direto e cada
//! dedo fica preso ao controle em que encostou. No PC o mouse vale por um dedo.
//!
//! Medidas em pontos da tela da central (área de 1264×676); `M` ajusta para outro tamanho.

use super::principal::{FONT_BOLD, FONT_REG};
use super::DjOsApp;
use crate::engine::fx::beats_label;
use crate::engine::rmx::{tempo_cena, Alavancas, Cena, Faixas, Params, Retrato, BANCOS, NOMES, PASSOS};
use crate::shared::{Cmd, CmdTx, Snapshot};
use crate::track::Track;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use std::f32::consts::{PI, TAU};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

pub const RMX1000: u8 = 0;
pub const IGNITE: u8 = 1;

const LARG: f32 = 1264.0;
const ALT: f32 = 676.0;

const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
const FUNDO: Color32 = c(13, 15, 18);
const BRANCO: Color32 = c(232, 238, 246);
const CINZA: Color32 = c(150, 160, 174);
const ESCURO: Color32 = c(24, 27, 32);
const CLARO: Color32 = c(168, 190, 214);
const AMBAR: Color32 = c(255, 190, 60);
const VERDE: Color32 = c(120, 235, 60);
const VERMELHO: Color32 = c(255, 62, 70);
const ROSA: Color32 = c(255, 84, 100);
const AZUL: Color32 = c(60, 165, 255);
const AZUL_VIVO: Color32 = c(24, 84, 240);
const LARANJA: Color32 = c(255, 110, 30);

const CENA_NOMES: [&str; 10] = ["BPF\nECHO", "ECHO", "NOISE", "SPIRAL\nUP", "REVERB\nUP", "HPF\nECHO", "LPF\nECHO", "CRUSH\nECHO", "SPIRAL\nDOWN", "REVERB\nDOWN"];
const ISO1: [&str; 4] = ["ISOLATOR", "CUT\n/ADD", "TRANS\n/ROLL", "GATE\n/DRIVE"];
const ISO2: [&str; 6] = ["TAPE ECHO", "REVERB", "DRIVE", "FILTER", "DUCKER", "RHYTHM"];
const ALAV: [&str; 6] = ["ECHO", "REVERB", "JUGGLE", "REVERSE", "SOLO", "STRETCH"];
const CORES: [&str; 6] = ["ECHO", "SPACE", "FILTER", "PITCH", "DECAY", "SWING"];
const FAIXA: [&str; 3] = ["LOW", "MID", "HI"];
/// Os dez botões do SAMPLE ROLL, na ordem de `PASSOS`.
const PASSO_NOMES: [&str; 10] = ["1/8", "1/4", "1/2", "1", "2", "1/6", "1/3", "2/3", "3/4", "4"];
/// ECHO TIME do IGNITE.
const TEMPOS: [f32; 6] = [1.0 / 16.0, 0.125, 0.25, 0.5, 0.75, 1.0];

/// Quanto cada efeito pesa no processador da central, em % do tempo do som (medido em 29/12/2026
/// com `peso_de_cada_efeito`, já sem o custo da máquina parada).
const PESO_CENA: [f32; 10] = [1.8, 2.3, 3.3, 3.2, 5.8, 1.8, 1.8, 1.9, 3.3, 6.2];
const PESO_ISO1: [f32; 4] = [4.2, 8.1, 7.7, 5.9];
const PESO_ISO2: [f32; 6] = [7.5, 10.2, 6.0, 6.1, 5.5, 7.2];
const PESO_ALAV: [f32; 6] = [7.3, 10.2, 5.8, 5.7, 6.3, 7.8];
/// Carga do motor (%) a partir da qual não entra mais efeito: o som não pode falhar.
const CARGA_MAX: f32 = 85.0;
/// Carga (%) em que os efeitos ligados saem sozinhos (ex.: o keylock entrou depois deles).
const CARGA_SOLTA: f32 = 93.0;

// ---------------------------------------------------------------------------------------------
// Dedos
// ---------------------------------------------------------------------------------------------

struct Dedo {
    id: u64,
    ini: Pos2,
    pos: Pos2,
    ant: Pos2,
    novo: bool,
    fim: bool,
    dono: Option<u32>,
    /// Valor do controle quando o dedo encostou.
    base: f32,
}

/// Os dedos na tela, já nas medidas do desenho.
#[derive(Default)]
struct Dedos {
    v: Vec<Dedo>,
    /// Já veio toque de verdade: o mouse (que o sistema imita com o 1º dedo) deixa de valer.
    toque: bool,
    agora: f64,
    /// Último toque curto: controle e hora (dois seguidos voltam o knob ao repouso).
    curto: Option<(u32, f64)>,
}

/// O que os dedos fizeram num controle neste quadro.
#[derive(Clone, Copy, Default)]
struct Toque {
    apertou: bool,
    segura: bool,
    soltou: bool,
    pos: Pos2,
    ant: Pos2,
}

impl Dedos {
    fn ler(&mut self, ctx: &egui::Context, m: &M) {
        let eventos = ctx.input(|i| {
            self.agora = i.time;
            i.events.clone()
        });
        if !self.toque && eventos.iter().any(|e| matches!(e, egui::Event::Touch { .. })) {
            self.toque = true;
            self.v.clear();
        }
        for e in eventos {
            match e {
                egui::Event::Touch { id, phase, pos, .. } => {
                    let pos = m.volta(pos);
                    match phase {
                        egui::TouchPhase::Start => self.encosta(id.0, pos),
                        egui::TouchPhase::Move => self.anda(id.0, pos),
                        egui::TouchPhase::End | egui::TouchPhase::Cancel => self.solta(id.0),
                    }
                }
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } if !self.toque => {
                    if pressed {
                        self.encosta(0, m.volta(pos));
                    } else {
                        self.solta(0);
                    }
                }
                egui::Event::PointerMoved(pos) if !self.toque => self.anda(0, m.volta(pos)),
                _ => {}
            }
        }
    }

    fn encosta(&mut self, id: u64, pos: Pos2) {
        // O mesmo dedo de novo sem ter saído: o fim do toque se perdeu.
        self.solta(id);
        self.v.push(Dedo { id, ini: pos, pos, ant: pos, novo: true, fim: false, dono: None, base: 0.0 });
    }

    fn anda(&mut self, id: u64, pos: Pos2) {
        if let Some(d) = self.v.iter_mut().find(|d| d.id == id && !d.fim) {
            d.pos = pos;
        }
    }

    fn solta(&mut self, id: u64) {
        for d in self.v.iter_mut().filter(|d| d.id == id) {
            d.fim = true;
        }
    }

    /// Fim do quadro: esquece quem saiu.
    fn fecha(&mut self) {
        let agora = self.agora;
        for d in self.v.iter().filter(|d| d.fim) {
            if let (Some(dono), true) = (d.dono, d.ini.distance(d.pos) < 10.0) {
                self.curto = Some((dono, agora));
            }
        }
        self.v.retain(|d| !d.fim);
        for d in self.v.iter_mut() {
            d.novo = false;
            d.ant = d.pos;
        }
    }

    fn pega(&mut self, id: u32, r: Rect) -> Toque {
        let mut t = Toque::default();
        for d in self.v.iter_mut() {
            if d.novo && d.dono.is_none() && r.contains(d.ini) {
                d.dono = Some(id);
                t.apertou = true;
            }
            if d.dono == Some(id) {
                t.segura |= !d.fim;
                t.soltou |= d.fim;
                t.pos = d.pos;
                t.ant = d.ant;
            }
        }
        t
    }

    /// Knob pequeno: arrastar para cima ou para a direita aumenta; dois toques voltam a `repouso`.
    /// `trava`: segura no repouso quando passa perto (o meio dos knobs de dois lados).
    fn gira(&mut self, id: u32, centro: Pos2, raio: f32, v: &mut f32, faixa: (f32, f32), repouso: f32, trava: bool) -> bool {
        let t = self.pega(id, Rect::from_center_size(centro, Vec2::splat(raio * 2.0)));
        let antes = *v;
        if t.apertou {
            let duplo = self.curto.is_some_and(|(q, h)| q == id && self.agora - h < 0.35);
            if duplo {
                *v = repouso;
                self.curto = None;
            }
        }
        let tam = faixa.1 - faixa.0;
        if let Some(d) = self.v.iter_mut().find(|d| d.dono == Some(id)) {
            if d.novo {
                d.base = *v;
            }
            let anda = d.pos - d.ini;
            if anda.length() > 3.0 {
                let bruto = d.base + (anda.x - anda.y) / 170.0 * tam;
                let preso = bruto.clamp(faixa.0, faixa.1);
                // Passou do fim: a volta responde na hora.
                d.base += preso - bruto;
                *v = if trava && (preso - repouso).abs() < tam * 0.025 { repouso } else { preso };
            }
        }
        *v != antes
    }
}

// ---------------------------------------------------------------------------------------------
// Desenho
// ---------------------------------------------------------------------------------------------

/// Pincel nas medidas do desenho.
struct M<'a> {
    p: &'a Painter,
    o: Pos2,
    s: f32,
}

fn escurece(col: Color32, f: f32) -> Color32 {
    c((col.r() as f32 * f) as u8, (col.g() as f32 * f) as u8, (col.b() as f32 * f) as u8)
}

fn caixa(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

fn polar(centro: Pos2, r: f32, a: f32) -> Pos2 {
    centro + vec2(a.cos(), a.sin()) * r
}

/// Ângulo do ponteiro de um knob (0 a 1): de baixo à esquerda até baixo à direita, por cima.
fn angulo(f: f32) -> f32 {
    PI * (0.75 + 1.5 * f)
}

impl M<'_> {
    fn new<'a>(p: &'a Painter, area: Rect) -> M<'a> {
        let s = (area.width() / LARG).min(area.height() / ALT);
        let sobra = area.size() - vec2(LARG, ALT) * s;
        M { p, o: area.min + sobra * 0.5, s }
    }
    fn vai(&self, q: Pos2) -> Pos2 {
        self.o + q.to_vec2() * self.s
    }
    fn volta(&self, q: Pos2) -> Pos2 {
        ((q - self.o) / self.s).to_pos2()
    }
    fn r(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.vai(r.min), self.vai(r.max))
    }
    fn cheio(&self, r: Rect, canto: f32, col: Color32) {
        self.p.rect_filled(self.r(r), canto * self.s, col);
    }
    fn borda(&self, r: Rect, canto: f32, w: f32, col: Color32) {
        self.p.rect_stroke(self.r(r), canto * self.s, Stroke::new(w * self.s, col));
    }
    fn linha(&self, a: Pos2, b: Pos2, w: f32, col: Color32) {
        self.p.line_segment([self.vai(a), self.vai(b)], Stroke::new(w * self.s, col));
    }
    fn circ(&self, centro: Pos2, r: f32, col: Color32) {
        self.p.circle_filled(self.vai(centro), r * self.s, col);
    }
    fn anel(&self, centro: Pos2, r: f32, w: f32, col: Color32) {
        self.p.circle_stroke(self.vai(centro), r * self.s, Stroke::new(w * self.s, col));
    }
    fn arco(&self, centro: Pos2, r: f32, a0: f32, a1: f32, w: f32, col: Color32) {
        let n = ((a1 - a0).abs() * r / 5.0).ceil().clamp(2.0, 90.0) as usize;
        let pts = (0..=n).map(|i| self.vai(polar(centro, r, a0 + (a1 - a0) * i as f32 / n as f32))).collect();
        self.p.add(Shape::line(pts, Stroke::new(w * self.s, col)));
    }
    /// Polígono convexo com a cor mudando de cima para baixo.
    fn degrade(&self, pts: &[Pos2], cima: Color32, baixo: Color32) {
        let (y0, y1) = pts.iter().fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q.y), b.max(q.y)));
        let mut mesh = Mesh::default();
        for q in pts {
            let f = (q.y - y0) / (y1 - y0).max(1.0);
            let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * f) as u8;
            mesh.colored_vertex(self.vai(*q), c(mix(cima.r(), baixo.r()), mix(cima.g(), baixo.g()), mix(cima.b(), baixo.b())));
        }
        for i in 1..pts.len() as u32 - 1 {
            mesh.add_triangle(0, i, i + 1);
        }
        self.p.add(Shape::mesh(mesh));
    }
    fn disco(&self, centro: Pos2, r: f32, cima: Color32, baixo: Color32) {
        let n = if r > 40.0 { 48 } else { 28 };
        let pts: Vec<Pos2> = (0..n).map(|i| polar(centro, r, TAU * i as f32 / n as f32)).collect();
        self.degrade(&pts, cima, baixo);
        // Contorno: esconde o serrilhado da malha.
        self.anel(centro, r, 1.2, escurece(baixo, 0.8));
    }
    fn setor(&self, centro: Pos2, r0: f32, r1: f32, a0: f32, a1: f32, col: Color32) {
        let n = 10u32;
        let mut mesh = Mesh::default();
        for i in 0..=n {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            mesh.colored_vertex(self.vai(polar(centro, r0, a)), col);
            mesh.colored_vertex(self.vai(polar(centro, r1, a)), col);
            if i > 0 {
                let k = i * 2;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k, k + 1);
            }
        }
        self.p.add(Shape::mesh(mesh));
    }
    fn fonte(&self, tam: f32, forte: bool) -> FontId {
        FontId::new(tam * self.s, FontFamily::Name(if forte { FONT_BOLD } else { FONT_REG }.into()))
    }
    /// Texto (uma ou mais linhas) com o meio em `q`, girado `a` radianos.
    fn texto_giro(&self, q: Pos2, s: &str, tam: f32, col: Color32, a: f32) {
        let mut job = egui::text::LayoutJob::simple(s.to_string(), self.fonte(tam, true), col, f32::INFINITY);
        job.halign = egui::Align::Center;
        for sec in &mut job.sections {
            sec.format.line_height = Some(tam * 1.05 * self.s);
        }
        let g = self.p.layout_job(job);
        let meio = g.rect.center().to_vec2();
        let giro = egui::emath::Rot2::from_angle(a);
        let pos = self.vai(q) - giro * meio;
        self.p.add(egui::epaint::TextShape::new(pos, g, col).with_angle(a));
    }
    fn texto(&self, q: Pos2, s: &str, tam: f32, col: Color32) {
        self.texto_giro(q, s, tam, col, 0.0);
    }
    /// Uma linha, encolhendo para caber em `larg`.
    fn cabe(&self, q: Pos2, al: Align2, s: &str, tam: f32, larg: f32, col: Color32) {
        let w = self.p.layout_no_wrap(s.to_string(), self.fonte(tam, true), col).size().x / self.s;
        let t = if w > larg { (tam * larg / w).max(8.0) } else { tam };
        self.p.text(self.vai(q), al, s, self.fonte(t, true), col);
    }

    /// Knob. `f` de 0 a 1.
    fn knob(&self, centro: Pos2, r: f32, f: f32) {
        self.circ(centro + vec2(0.0, r * 0.10), r * 1.08, Color32::from_black_alpha(110));
        self.disco(centro, r, c(92, 102, 116), c(26, 30, 36));
        self.disco(centro, r * 0.86, c(54, 61, 71), c(32, 36, 43));
        let a = angulo(f);
        self.linha(polar(centro, r * 0.30, a), polar(centro, r * 0.86, a), (r * 0.09).max(2.5), BRANCO);
    }
    /// Escala em volta do knob: o traço claro e, por cima, o quanto está girado a partir de `de`.
    fn escala(&self, centro: Pos2, r: f32, de: f32, f: f32, col: Color32, acesa: bool) {
        self.arco(centro, r, angulo(0.0), angulo(1.0), 2.5, col.gamma_multiply(0.55));
        if acesa && (f - de).abs() > 0.004 {
            self.arco(centro, r, angulo(de), angulo(f), 4.5, col);
        }
    }
    /// Knob pequeno com os dois pontinhos das pontas.
    fn knobinho(&self, centro: Pos2, r: f32, f: f32) {
        self.circ(polar(centro, r + 9.0, angulo(0.0)), 2.0, BRANCO);
        self.circ(polar(centro, r + 9.0, angulo(1.0)), 2.0, BRANCO);
        self.circ(centro - vec2(0.0, r + 9.0), 1.6, CINZA);
        self.knob(centro, r, f);
    }

    /// Botão retangular: contorno da cor; aceso, cheio.
    fn botao(&self, r: Rect, nome: &str, tam: f32, col: Color32, luz: Luz) {
        self.cheio(r.translate(vec2(0.0, 2.0)), 4.0, Color32::from_black_alpha(120));
        let (fundo, letra) = match luz {
            Luz::Apagado => (ESCURO, col),
            Luz::Meio => (escurece(col, 0.32), col),
            Luz::Aceso => (col, c(12, 14, 18)),
        };
        self.cheio(r, 4.0, fundo);
        self.borda(r.shrink(1.0), 4.0, 2.0, if luz == Luz::Apagado { escurece(col, 0.62) } else { col });
        if nome.contains('\n') {
            self.texto(r.center(), nome, tam, letra);
        } else {
            self.cabe(r.center(), Align2::CENTER_CENTER, nome, tam, r.width() - 6.0, letra);
        }
    }
    /// Sinal de menos ou de mais.
    fn sinal(&self, q: Pos2, mais: bool) {
        self.linha(q - vec2(6.0, 0.0), q + vec2(6.0, 0.0), 2.5, BRANCO);
        if mais {
            self.linha(q - vec2(0.0, 6.0), q + vec2(0.0, 6.0), 2.5, BRANCO);
        }
    }
    /// Dígitos de 7 traços, inclinados.
    fn digitos(&self, x: f32, y: f32, w: f32, h: f32, txt: &str, col: Color32) {
        const SEG: [u8; 10] = [0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F];
        for (i, ch) in txt.chars().enumerate() {
            let x = x + i as f32 * (w + 9.0);
            let q = |fx: f32, fy: f32| pos2(x + fx * w + (1.0 - fy) * h * 0.10, y + fy * h);
            let tracos = [
                (q(0.12, 0.0), q(0.88, 0.0)),
                (q(1.0, 0.07), q(1.0, 0.43)),
                (q(1.0, 0.57), q(1.0, 0.93)),
                (q(0.12, 1.0), q(0.88, 1.0)),
                (q(0.0, 0.57), q(0.0, 0.93)),
                (q(0.0, 0.07), q(0.0, 0.43)),
                (q(0.12, 0.5), q(0.88, 0.5)),
            ];
            let bits = ch.to_digit(10).map_or(0x40 * u8::from(ch == '-'), |d| SEG[d as usize]);
            for (k, (a, b)) in tracos.into_iter().enumerate() {
                self.linha(a, b, 4.5, if bits >> k & 1 == 1 { col } else { escurece(col, 0.13) });
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Luz {
    Apagado,
    Meio,
    Aceso,
}

fn luz(on: bool) -> Luz {
    if on {
        Luz::Aceso
    } else {
        Luz::Apagado
    }
}

// ---------------------------------------------------------------------------------------------
// Estado
// ---------------------------------------------------------------------------------------------

/// O que as três famílias de efeito têm em comum na hora de escolher.
trait Efeito: Copy {
    fn on(&self) -> bool;
    fn liga(&mut self, on: bool);
    /// Fica com a posição do controle de outro (o knob é um só: não pula ao trocar de efeito).
    fn posicao_de(&mut self, o: &Self);
    fn zera(&mut self);
}
macro_rules! efeito {
    ($t:ty, $zero:expr) => {
        impl Efeito for $t {
            fn on(&self) -> bool {
                self.on
            }
            fn liga(&mut self, on: bool) {
                self.on = on;
            }
            fn posicao_de(&mut self, o: &Self) {
                self.v = o.v;
            }
            fn zera(&mut self) {
                self.v = $zero;
            }
        }
    };
}
efeito!(Faixas, [0.0; 3]);
efeito!(Alavancas, [false; 3]);
efeito!(Cena, 0.0);

fn algum<E: Efeito>(v: &[E]) -> bool {
    v.iter().any(|e| e.on())
}

fn peso<E: Efeito>(v: &[E], pesos: &[f32]) -> f32 {
    v.iter().zip(pesos).filter(|(e, _)| e.on()).map(|(_, p)| p).sum()
}

/// Toque no botão do efeito `k`. Devolve se ligou um efeito novo.
///
/// - Sem misturar: um por vez; tocar em outro troca (o knob fica onde está) e tocar no mesmo
///   desliga.
/// - Misturando: o novo entra junto, com o knob no zero, e passa a ser o do knob (piscando).
///   Tocar num que já está ligado passa o knob para ele; tocar no que está piscando desliga.
fn escolher<E: Efeito>(v: &mut [E], foco: &mut usize, k: usize, misturar: bool) -> bool {
    if v[k].on() {
        if *foco != k {
            *foco = k;
            return false;
        }
        v[k].liga(false);
        if let Some(o) = v.iter().position(|e| e.on()) {
            *foco = o;
        }
        return false;
    }
    if misturar && algum(v) {
        v[k].zera();
    } else {
        let de = v[*foco];
        v[k].posicao_de(&de);
        v.iter_mut().for_each(|e| e.liga(false));
    }
    v[k].liga(true);
    *foco = k;
    true
}

fn so_o_foco<E: Efeito>(v: &mut [E], foco: usize) {
    for (i, e) in v.iter_mut().enumerate() {
        if i != foco {
            e.liga(false);
        }
    }
}

fn limpa<E: Efeito>(v: &mut [E]) {
    for e in v {
        e.liga(false);
        e.zera();
    }
}

/// O que vem de fora para as telas.
pub struct Fora<'a> {
    pub r: Retrato,
    /// Decks da frente (esquerda e direita).
    pub lados: [usize; 2],
    /// CONFIG: mais de um efeito por vez.
    pub misturar: bool,
    pub samples: &'a [Option<Arc<Track>>],
}

pub struct Tela {
    /// A tela da máquina está aberta.
    pub aberta: bool,
    /// Máquina escolhida (`RMX1000` ou `IGNITE`): só ela trabalha, nunca as duas.
    maq: u8,
    /// EXT: a máquina escolhida está no caminho do som.
    ext: bool,
    p: Params,
    enviado: Params,
    dedos: Dedos,
    // Efeito que o knob controla em cada seção.
    foco_cena: usize,
    foco_iso1: usize,
    foco_iso2: usize,
    foco_alav: usize,
    /// Alavancas travadas em cima (HOLD), por efeito.
    trava: [[bool; 3]; 6],
    hold: [bool; 2],
    /// OVERDUB e HOLD apertados serviram de "shift" para um som (apagar, silenciar).
    usado: [[bool; 2]; 2],
    /// X-PAD da máquina 1: 0 = ROLL, 1 a 4 = som.
    xsel: usize,
    /// Banco da máquina 2: 0 a 3 de fábrica, 4 e 5 os samples da pessoa.
    banco2: usize,
    /// Release echo da máquina 2: false = DRY, true = MUTE.
    mute2: bool,
    taps: Vec<f64>,
    vu: [f32; 2],
    /// Carga do motor (%), do contador da saída de som.
    carga: f32,
    /// Medida nova de `carga`, para quem mais precisa dela (os efeitos dos decks).
    pub mediu: Option<f32>,
    conta: (u64, u64, f64),
    /// Medidas seguidas acima de `CARGA_SOLTA`.
    cheio: u8,
    aviso: Option<String>,
}

impl Default for Tela {
    fn default() -> Self {
        let p = Params::default();
        Self {
            aberta: false,
            maq: RMX1000,
            ext: true,
            p,
            enviado: Params { usa: 0, ..p },
            dedos: Dedos::default(),
            foco_cena: 1,
            foco_iso1: 0,
            foco_iso2: 0,
            foco_alav: 0,
            trava: [[false; 3]; 6],
            hold: [false; 2],
            usado: [[false; 2]; 2],
            xsel: 1,
            banco2: p.bat2.banco as usize,
            mute2: false,
            taps: Vec::new(),
            vu: [0.0; 2],
            carga: 0.0,
            mediu: None,
            conta: (0, 0, 0.0),
            cheio: 0,
            aviso: None,
        }
    }
}

// Números dos controles (cada dedo fica preso a um).
mod id {
    pub const ENTRADA: u32 = 1; // +2
    pub const QUANTIZE: u32 = 3;
    pub const MENOS: u32 = 4;
    pub const MAIS: u32 = 5;
    pub const AUTO: u32 = 6;
    pub const TAP: u32 = 7;
    pub const RESET: u32 = 8;
    pub const SYNC: u32 = 9;
    pub const FONTE: u32 = 10; // +2
    pub const FAIXA: u32 = 20; // +3
    pub const ISO: u32 = 30; // +6
    pub const BANCO: u32 = 40; // +2
    pub const SOM: u32 = 50; // +5
    pub const NIVEL: u32 = 60;
    pub const TOM: u32 = 61;
    pub const XPAD: u32 = 62;
    pub const OVERDUB: u32 = 63;
    pub const HOLD: u32 = 64;
    pub const SUB1: u32 = 65;
    pub const SUB2: u32 = 66;
    pub const COR: u32 = 67;
    pub const COR_V: u32 = 68;
    pub const RODA: u32 = 70;
    pub const RODA_KNOB: u32 = 71;
    pub const SOLTA: u32 = 72;
    pub const SOLTA_TIPO: u32 = 73;
    pub const ALVO: u32 = 80; // +3
    pub const ALAV: u32 = 90; // +6
    pub const ALAVANCA: u32 = 100; // +3
    pub const GRADE: u32 = 110; // +10
    pub const ENCODER: u32 = 130;
}

impl Tela {
    /// Alguma coisa mexendo no som (para a luz na barra quando a tela está fechada).
    pub fn ativa(&self) -> bool {
        let p = &self.p;
        self.ext
            && if self.maq == RMX1000 {
                algum(&p.cenas) || algum(&p.iso1) || p.roll > 0.0 || p.bat1.rolls != 0 || p.bat1.overdub || p.solta1_pos > 0
            } else {
                algum(&p.iso2) || algum(&p.alav) || p.bat2.rolls != 0 || p.bat2.overdub || p.solta2 > 0
            }
    }

    /// Escolhe a máquina; a que sai desliga tudo.
    pub fn troca(&mut self, maq: u8) {
        if maq != self.maq {
            self.larga();
            self.limpa_tudo(self.maq);
            self.maq = maq;
        }
    }

    /// O que vai ao motor: com o EXT desligado a música passa direto (os controles ficam como estão).
    fn para_o_motor(&self) -> Params {
        let mut p = self.p;
        if !self.ext {
            limpa(&mut p.cenas);
            limpa(&mut p.iso1);
            limpa(&mut p.iso2);
            limpa(&mut p.alav);
            (p.entrada, p.saida, p.musica1, p.musica2) = (1.0, 1.0, true, true);
            (p.roll, p.solta1_pos, p.solta2) = (0.0, 0, 0);
            (p.bat1.rolls, p.bat2.rolls) = (0, 0);
            (p.bat1.volume, p.bat2.volume) = (0.0, 0.0);
        } else if self.maq == RMX1000 {
            p.musica2 = true;
        } else {
            (p.entrada, p.saida, p.musica1) = (1.0, 1.0, true);
        }
        // Fora de uso (tela fechada e nada ligado), a máquina dorme: não gasta processador.
        let mexe = if self.maq == RMX1000 { p.entrada != 1.0 || p.saida != 1.0 || !p.musica1 } else { !p.musica2 };
        p.usa = if self.ext && (self.aberta || self.ativa() || mexe) { 1 << self.maq } else { 0 };
        if p.usa == 0 {
            p.alvo = 0;
        }
        p
    }

    fn limpa_efeitos(&mut self, maq: u8) {
        if maq == RMX1000 {
            limpa(&mut self.p.cenas);
            limpa(&mut self.p.iso1);
        } else {
            limpa(&mut self.p.iso2);
            limpa(&mut self.p.alav);
            self.trava = Default::default();
        }
    }

    /// Soltou o RELEASE: tudo desta máquina desliga, como no aparelho.
    fn limpa_tudo(&mut self, maq: u8) {
        self.limpa_efeitos(maq);
        self.hold[maq as usize] = false;
        let b = if maq == RMX1000 { &mut self.p.bat1 } else { &mut self.p.bat2 };
        b.rolls = 0;
        b.overdub = false;
        b.mudo = [false; 4];
        if maq == RMX1000 {
            self.p.roll = 0.0;
        }
    }

    /// Cabe mais este peso no processador, saindo `sai`? Não cabendo, avisa.
    fn tem_folga(&mut self, entra: f32, sai: f32) -> bool {
        let fica = self.carga + entra - sai;
        if fica > CARGA_MAX {
            self.aviso = Some(format!("Sem folga para mais este efeito (som usando {:.0}% do processador)", self.carga));
            return false;
        }
        // Conta já este peso, até a próxima medida.
        self.carga = fica.max(0.0);
        true
    }

    /// Botão de efeito. `secao`: 0 cena, 1 isolate 1, 2 isolate 2, 3 alavanca.
    fn escolhe(&mut self, secao: usize, k: usize, misturar: bool) {
        let p = &self.p;
        let (ligado, entra, aqui) = match secao {
            0 => (p.cenas[k].on, PESO_CENA[k], peso(&p.cenas, &PESO_CENA)),
            1 => (p.iso1[k].on, PESO_ISO1[k], peso(&p.iso1, &PESO_ISO1)),
            2 => (p.iso2[k].on, PESO_ISO2[k], peso(&p.iso2, &PESO_ISO2)),
            _ => (p.alav[k].on, PESO_ALAV[k], peso(&p.alav, &PESO_ALAV)),
        };
        if !ligado {
            let sai = if misturar { 0.0 } else { aqui };
            if !self.tem_folga(entra, sai) {
                return;
            }
        }
        let p = &mut self.p;
        match secao {
            0 => {
                escolher(&mut p.cenas, &mut self.foco_cena, k, misturar);
            }
            1 => {
                escolher(&mut p.iso1, &mut self.foco_iso1, k, misturar);
            }
            2 => {
                escolher(&mut p.iso2, &mut self.foco_iso2, k, misturar);
            }
            _ => {
                let de = self.trava[self.foco_alav];
                let sozinho = !(misturar && algum(&p.alav));
                if escolher(&mut p.alav, &mut self.foco_alav, k, misturar) {
                    self.trava[k] = if sozinho { de } else { [false; 3] };
                }
            }
        }
    }

    /// A tela saiu da frente (browser, configuração, outra máquina): solta o que estava seguro no
    /// dedo; o que está travado (HOLD, efeitos ligados) continua.
    fn larga(&mut self) {
        self.dedos.v.clear();
        if self.p.solta1_pos > 0 {
            self.p.solta1_pos = 0;
            self.limpa_tudo(RMX1000);
        }
        if self.p.solta2 > 0 {
            self.p.solta2 = 0;
            self.limpa_tudo(IGNITE);
        }
        if !self.hold[0] {
            self.p.roll = 0.0;
            self.p.bat1.rolls = 0;
        }
        if !self.hold[1] {
            self.p.bat2.rolls = 0;
        }
        for (a, t) in self.p.alav.iter_mut().zip(&self.trava) {
            a.v = *t;
        }
    }

    /// Uma vez por quadro, com ou sem a tela aberta: opção do CONFIG, medida de carga e envio.
    pub fn passo(&mut self, visivel: bool, misturar: bool, agora: f64, cmd: &CmdTx) -> Option<String> {
        let mut aviso = None;
        if !visivel && !self.dedos.v.is_empty() {
            self.larga();
        }
        if !misturar {
            so_o_foco(&mut self.p.cenas, self.foco_cena);
            so_o_foco(&mut self.p.iso1, self.foco_iso1);
            so_o_foco(&mut self.p.iso2, self.foco_iso2);
            so_o_foco(&mut self.p.alav, self.foco_alav);
        }
        if agora - self.conta.2 > 0.5 {
            let (o, s) = (crate::audio_out::OCUPADO_NS.load(Relaxed), crate::audio_out::SOM_NS.load(Relaxed));
            // O registro zera os contadores de tempos em tempos: aí esta janela não conta.
            if o >= self.conta.0 && s > self.conta.1 {
                self.carga = (o - self.conta.0) as f32 * 100.0 / (s - self.conta.1) as f32;
                self.mediu = Some(self.carga);
                aviso = self.alivia();
            }
            self.conta = (o, s, agora);
        }
        let p = self.para_o_motor();
        if p != self.enviado {
            cmd.send(Cmd::Rmx(p));
            self.enviado = p;
        }
        aviso
    }

    /// Processador no limite por 1 s (duas medidas) com efeito ligado: melhor perder o efeito do que
    /// o som picotar.
    fn alivia(&mut self) -> Option<String> {
        self.cheio = if self.carga > CARGA_SOLTA { self.cheio + 1 } else { 0 };
        let p = &self.p;
        let tem = self.ext && (algum(&p.cenas) || algum(&p.iso1) || algum(&p.iso2) || algum(&p.alav));
        if self.cheio < 2 || !tem {
            return None;
        }
        self.cheio = 0;
        self.limpa_efeitos(self.maq);
        Some("Processador no limite: os efeitos foram desligados para o som não falhar".into())
    }

    pub fn desenha(&mut self, p: &Painter, area: Rect, f: &Fora, cmd: &CmdTx) -> Option<String> {
        let m = M::new(p, area);
        p.rect_filled(area.expand(8.0), 0.0, FUNDO);
        self.dedos.ler(p.ctx(), &m);
        for (v, pico) in self.vu.iter_mut().zip([f.r.pico_in, f.r.pico_out]) {
            *v = pico.max(*v * 0.90);
        }
        if self.maq == IGNITE {
            self.ignite(&m, f, cmd);
        } else {
            self.rmx1000(&m, f, cmd);
        }
        self.dedos.fecha();
        self.aviso.take()
    }

    fn tap(&mut self) {
        let t = self.dedos.agora;
        if self.taps.last().is_some_and(|u| t - u > 2.0) {
            self.taps.clear();
        }
        self.taps.push(t);
        if self.taps.len() > 8 {
            self.taps.remove(0);
        }
        if let [a, .., b] = self.taps[..] {
            let bpm = 60.0 * (self.taps.len() - 1) as f64 / (b - a).max(0.01);
            self.p.bpm_manual = bpm.clamp(40.0, 250.0) as f32;
            self.p.tap = self.p.tap.wrapping_add(1);
        }
    }

    /// QUANTIZE à parte, os controles de tempo são os mesmos nas duas máquinas.
    fn automatico(&mut self) {
        self.p.bpm_manual = 0.0;
        self.taps.clear();
    }

    /// Botões MASTER / DECK / DECK: onde as máquinas entram.
    fn alvo(&mut self, m: &M, r: [Rect; 3], f: &Fora) {
        for (k, r) in r.into_iter().enumerate() {
            let a = self.p.alvo as usize;
            // O deck escolhido continua no botão do lado dele mesmo que outro venha para a frente.
            let aqui = a > 0 && k > 0 && (a - 1) % 2 == k - 1;
            let (nome, on) = match k {
                0 => ("MASTER".to_string(), a == 0),
                _ if aqui => (format!("DECK {a}"), true),
                _ => (format!("DECK {}", f.lados[k - 1] + 1), false),
            };
            if self.dedos.pega(id::ALVO + k as u32, r.expand(3.0)).apertou {
                self.p.alvo = if k == 0 { 0 } else { f.lados[k - 1] as u8 + 1 };
            }
            m.cheio(r, 3.0, if on { AZUL_VIVO } else { ESCURO });
            m.borda(r, 3.0, 1.5, if on { AZUL } else { CINZA });
            m.cabe(r.center(), Align2::CENTER_CENTER, &nome, 13.0, r.width() - 6.0, BRANCO);
        }
    }

    /// OVERDUB e HOLD: toque curto liga e desliga; segurando, são o "shift" dos sons (apagar e
    /// silenciar). Devolve se cada um está apertado.
    fn over_hold(&mut self, maq: usize, over: Rect, hold: Rect) -> [bool; 2] {
        let o = self.dedos.pega(id::OVERDUB, over);
        let h = self.dedos.pega(id::HOLD, hold);
        for (k, t) in [o, h].into_iter().enumerate() {
            if t.apertou {
                self.usado[maq][k] = false;
            }
            if t.soltou && !self.usado[maq][k] {
                if k == 0 {
                    let b = if maq == 0 { &mut self.p.bat1 } else { &mut self.p.bat2 };
                    b.overdub = !b.overdub;
                } else {
                    self.hold[maq] = !self.hold[maq];
                    if !self.hold[maq] {
                        if maq == 0 {
                            self.p.roll = 0.0;
                            self.p.bat1.rolls = 0;
                        } else {
                            self.p.bat2.rolls = 0;
                        }
                    }
                }
            }
        }
        [o.segura, h.segura]
    }

    /// Botão de um som: toca; com OVERDUB apertado apaga, com HOLD apertado silencia.
    fn som(&mut self, maq: usize, som: usize, shift: [bool; 2], cmd: &CmdTx) {
        let b = if maq == 0 { &mut self.p.bat1 } else { &mut self.p.bat2 };
        if shift[0] {
            self.usado[maq][0] = true;
            cmd.send(Cmd::RmxApagar { maq, som });
        } else if shift[1] {
            self.usado[maq][1] = true;
            b.mudo[som] = !b.mudo[som];
        } else {
            b.sel = som as u8;
            cmd.send(Cmd::RmxPad { maq, som });
        }
    }

    // ---------------------------------------------------------------------------- RMX 1000

    fn rmx1000(&mut self, m: &M, f: &Fora, cmd: &CmdTx) {
        let pisca = f.r.fase.fract() < 0.5;
        let agora = f.r;

        // Volumes de entrada e saída e os medidores.
        for (k, (nome, x)) in [("INPUT\nLEVEL", 52.0), ("OUTPUT\nLEVEL", 452.0)].into_iter().enumerate() {
            let q = pos2(x, 82.0);
            let v = if k == 0 { &mut self.p.entrada } else { &mut self.p.saida };
            self.dedos.gira(id::ENTRADA + k as u32, q, 38.0, v, (0.0, 2.0), 1.0, true);
            let v = *v;
            m.texto(pos2(x, 24.0), nome, 12.0, BRANCO);
            m.knobinho(q, 20.0, v / 2.0);
        }
        const DB: [f32; 10] = [-15.0, -9.0, -6.0, -3.0, -1.0, 0.0, 1.0, 3.0, 5.0, 9.0];
        for (k, (nome, y)) in [("INPUT", 24.0), ("OUTPUT", 84.0)].into_iter().enumerate() {
            m.borda(caixa(102.0, y - 10.0, 56.0, 20.0), 3.0, 1.5, CINZA);
            m.texto(pos2(130.0, y), nome, 12.0, BRANCO);
            let db = 20.0 * self.vu[k].max(1e-5).log10();
            for i in 0..20 {
                let lim = DB[i / 2] - if i % 2 == 0 { 1.5 } else { 0.0 };
                let cor = if i < 12 { c(70, 230, 60) } else if i < 18 { c(255, 170, 40) } else { VERMELHO };
                m.cheio(caixa(170.0 + i as f32 * 11.6, y - 9.0, 8.6, 18.0), 1.0, if db >= lim { cor } else { c(38, 43, 50) });
            }
        }
        for (i, d) in DB.iter().enumerate() {
            let s = if i == 9 { "OVER".to_string() } else { format!("{d:.0}") };
            m.texto(pos2(180.0 + i as f32 * 23.2, 54.0), &s, 11.0, BRANCO);
        }
        m.texto(pos2(146.0, 54.0), "dB", 11.0, BRANCO);

        // QUANTIZE, NUDGE, BPM, AUTO e TAP.
        let r = caixa(500.0, 10.0, 88.0, 36.0);
        if self.dedos.pega(id::QUANTIZE, r.expand(4.0)).apertou {
            self.p.quantize = !self.p.quantize;
        }
        m.botao(r, "QUANTIZE", 13.0, ROSA, if self.p.quantize { Luz::Meio } else { Luz::Apagado });
        m.texto(pos2(544.0, 60.0), "NUDGE", 12.0, BRANCO);
        for (k, s) in ["−", "+"].into_iter().enumerate() {
            let r = caixa(500.0 + k as f32 * 48.0, 70.0, 40.0, 34.0);
            let t = self.dedos.pega(id::MENOS + k as u32, r.expand(4.0));
            if t.apertou {
                self.p.ajuste += if k == 0 { -1.0 } else { 1.0 } / 64.0;
            }
            m.cheio(r, 4.0, if t.segura { c(110, 122, 140) } else { c(58, 66, 78) });
            m.sinal(r.center(), s == "+");
        }
        let bpm = if agora.bpm > 0.0 { format!("{:>3.0}", agora.bpm) } else { "---".into() };
        m.digitos(608.0, 38.0, 20.0, 40.0, &bpm, VERMELHO);
        m.texto(pos2(708.0, 72.0), "BPM", 13.0, BRANCO);
        let r = caixa(738.0, 10.0, 60.0, 36.0);
        if self.dedos.pega(id::AUTO, r.expand(4.0)).apertou {
            self.automatico();
        }
        m.botao(r, "AUTO", 14.0, ROSA, if self.p.bpm_manual <= 0.0 { Luz::Meio } else { Luz::Apagado });
        let q = pos2(768.0, 82.0);
        let t = self.dedos.pega(id::TAP, Rect::from_center_size(q, Vec2::splat(56.0)));
        if t.apertou {
            self.tap();
        }
        m.circ(q + vec2(0.0, 3.0), 27.0, Color32::from_black_alpha(120));
        m.disco(q, 25.0, if t.segura { c(130, 142, 160) } else { c(78, 88, 102) }, c(36, 41, 49));
        m.texto(q, "TAP", 14.0, BRANCO);

        // Painel em seta com o ISOLATE FX.
        let seta = [pos2(14.0, 122.0), pos2(690.0, 122.0), pos2(806.0, 218.0), pos2(690.0, 314.0), pos2(14.0, 314.0)];
        m.degrade(&seta, c(176, 197, 220), c(128, 148, 172));
        m.degrade(&[pos2(20.0, 166.0), pos2(116.0, 218.0), pos2(20.0, 270.0)], c(40, 45, 53), c(26, 30, 36));
        m.texto(pos2(56.0, 218.0), "FX\nSOURCE", 12.0, BRANCO);
        for (k, (nome, y)) in [("INPUT", 128.0), ("X-PAD", 272.0)].into_iter().enumerate() {
            let r = caixa(22.0, y, 78.0, 36.0);
            let v = if k == 0 { &mut self.p.musica1 } else { &mut self.p.bat1_fx };
            if self.dedos.pega(id::FONTE + k as u32, r.expand(4.0)).apertou {
                *v = !*v;
            }
            m.botao(r, nome, 14.0, AMBAR, if *v { Luz::Meio } else { Luz::Apagado });
        }
        m.texto(pos2(390.0, 137.0), "ISOLATE FX", 14.0, c(20, 26, 34));
        for (k, x) in [212.0, 282.0, 430.0, 500.0].into_iter().enumerate() {
            let r = caixa(x, 128.0, 66.0, 36.0);
            if self.dedos.pega(id::ISO + k as u32, r.expand(2.0)).apertou {
                self.escolhe(1, k, f.misturar);
            }
            let on = self.p.iso1[k].on;
            m.botao(r, ISO1[k], 12.0, AMBAR, luz(on && (self.foco_iso1 != k || pisca)));
        }
        let iso = &mut self.p.iso1[self.foco_iso1];
        for (k, x) in [178.0, 390.0, 602.0].into_iter().enumerate() {
            let q = pos2(x, 236.0);
            self.dedos.gira(id::FAIXA + k as u32, q, 66.0, &mut iso.v[k], (-1.0, 1.0), 0.0, true);
            let v = (iso.v[k] + 1.0) / 2.0;
            m.circ(q, 64.0, c(104, 122, 144));
            m.escala(q, 60.0, 0.5, v, if iso.on { AMBAR } else { BRANCO }, true);
            m.knob(q, 50.0, v);
            m.texto(pos2(x + 82.0, 254.0), FAIXA[k], 16.0, c(20, 26, 34));
        }

        // X-PAD: banco, ROLL e os quatro sons.
        let r = caixa(22.0, 336.0, 96.0, 40.0);
        if self.dedos.pega(id::BANCO, r.expand(3.0)).apertou {
            self.p.bat1.banco = (self.p.bat1.banco + 1) % BANCOS.len() as u8;
        }
        m.botao(r, "BANK", 13.0, CLARO, Luz::Apagado);
        m.linha(pos2(124.0, 332.0), pos2(560.0, 332.0), 1.5, CINZA);
        let banco = self.p.bat1.banco as usize % 4;
        let shift = self.over_hold(0, caixa(592.0, 336.0, 60.0, 50.0), caixa(588.0, 420.0, 68.0, 68.0));
        for k in 0..5 {
            let r = caixa(134.0 + k as f32 * 88.0, 342.0, 80.0, 40.0);
            if k > 0 {
                let b = Rect::from_center_size(pos2(r.center().x, 332.0), vec2(24.0, 16.0));
                m.cheio(b, 2.0, if banco == k - 1 { VERDE } else { FUNDO });
                m.borda(b, 2.0, 1.2, if banco == k - 1 { VERDE } else { CINZA });
                m.texto(b.center(), &k.to_string(), 11.0, if banco == k - 1 { ESCURO } else { BRANCO });
            }
            if self.dedos.pega(id::SOM + k as u32, r.expand(3.0)).apertou {
                if k > 0 {
                    self.som(0, k - 1, shift, cmd);
                }
                if !shift[0] && !shift[1] {
                    self.xsel = k;
                }
            }
            let (nome, tocando, mudo) = if k == 0 { ("ROLL", self.p.roll > 0.0, false) } else { (NOMES[banco][k - 1], agora.tocando >> (k - 1) & 1 == 1, self.p.bat1.mudo[k - 1]) };
            let l = if tocando { Luz::Aceso } else if self.xsel == k { Luz::Meio } else { Luz::Apagado };
            m.botao(r, nome, 13.0, if mudo { c(110, 118, 128) } else { VERDE }, l);
            if k > 0 && agora.gravados >> (k - 1) & 1 == 1 {
                m.circ(pos2(r.right() - 8.0, r.top() + 8.0), 3.5, VERMELHO);
            }
        }
        m.texto(pos2(366.0, 392.0), "X-PAD FX", 13.0, BRANCO);
        let q = pos2(52.0, 470.0);
        self.dedos.gira(id::NIVEL, q, 44.0, &mut self.p.bat1.volume, (0.0, 1.0), 0.8, false);
        self.p.roll_vol = self.p.bat1.volume;
        m.texto(pos2(52.0, 414.0), "X-PAD\nLEVEL", 12.0, BRANCO);
        m.knobinho(q, 24.0, self.p.bat1.volume);
        let q = pos2(146.0, 470.0);
        self.dedos.gira(id::TOM, q, 44.0, &mut self.p.bat1.tom, (-1.0, 1.0), 0.0, true);
        m.texto(pos2(146.0, 418.0), "PITCH", 12.0, BRANCO);
        m.knobinho(q, 30.0, (self.p.bat1.tom + 1.0) / 2.0);

        // Faixa de toque: cada quinto é um ritmo.
        let r = caixa(206.0, 410.0, 360.0, 108.0);
        let t = self.dedos.pega(id::XPAD, r.expand(6.0));
        let zona = |x: f32| (((x - r.left()) / r.width() * 5.0).floor().clamp(0.0, 4.0)) as usize;
        if t.segura {
            let z = zona(t.pos.x);
            if self.xsel == 0 {
                self.p.roll = PASSOS[z];
                self.p.bat1.rolls = 0;
            } else {
                self.p.roll = 0.0;
                self.p.bat1.sel = self.xsel as u8 - 1;
                self.p.bat1.rolls = 1 << z;
            }
        } else if t.soltou && !self.hold[0] {
            self.p.roll = 0.0;
            self.p.bat1.rolls = 0;
        }
        let acesa = if self.p.roll > 0.0 { PASSOS.iter().position(|b| *b == self.p.roll) } else { (self.p.bat1.rolls != 0).then(|| self.p.bat1.rolls.trailing_zeros() as usize) };
        m.cheio(r.expand(7.0), 14.0, c(34, 38, 45));
        m.borda(r.expand(7.0), 14.0, 2.0, c(70, 78, 90));
        m.cheio(r, 4.0, c(10, 12, 15));
        self.pontos(m, r, acesa, t.segura.then_some(t.pos));
        for (i, s) in ["1/8", "1/4", "1/2", "1/1", "2/1"].into_iter().enumerate() {
            m.texto(pos2(r.left() + (i as f32 + 0.5) * r.width() / 5.0, 538.0), s, 13.0, if acesa == Some(i) { AZUL } else { BRANCO });
        }
        // OVERDUB e HOLD.
        m.texto(pos2(622.0, 330.0), "OVERDUB", 12.0, BRANCO);
        let on = self.p.bat1.overdub;
        let r = caixa(602.0, 342.0, 40.0, 38.0);
        m.botao(r, "", 12.0, if shift[0] { BRANCO } else { VERDE }, if on { luz(pisca) } else { Luz::Meio });
        m.texto(pos2(622.0, 396.0), "DELETE", 12.0, BRANCO);
        let q = pos2(622.0, 454.0);
        m.circ(q, 30.0, if self.hold[0] { VERDE } else { ESCURO });
        m.anel(q, 30.0, 3.0, if shift[1] { BRANCO } else { VERDE });
        m.texto(q, "HOLD", 14.0, if self.hold[0] { ESCURO } else { VERDE });
        m.texto(pos2(622.0, 500.0), "MUTE", 12.0, BRANCO);
        m.linha(pos2(580.0, 454.0), pos2(590.0, 454.0), 2.0, CINZA);

        self.cena(m, f, pisca);

        // RELEASE FX: tipo e alavanca.
        m.texto(pos2(1220.0, 30.0), "RELEASE FX", 14.0, BRANCO);
        let r = caixa(1180.0, 44.0, 80.0, 34.0);
        let t = self.dedos.pega(id::SOLTA_TIPO, Rect::from_min_max(r.min - vec2(6.0, 4.0), pos2(1264.0, 112.0)));
        if t.segura && self.p.solta1_pos == 0 {
            self.p.solta1 = ((t.pos.x - 1174.0) / 30.0).clamp(0.0, 2.0) as u8;
        }
        m.cheio(r, 5.0, c(8, 9, 11));
        m.borda(r, 5.0, 1.5, c(70, 78, 90));
        let x = r.left() + 3.0 + self.p.solta1 as f32 * 25.0;
        m.degrade(&[pos2(x, 47.0), pos2(x + 24.0, 47.0), pos2(x + 24.0, 75.0), pos2(x, 75.0)], c(120, 132, 150), c(60, 68, 80));
        m.linha(pos2(x + 12.0, 50.0), pos2(x + 12.0, 72.0), 2.0, BRANCO);
        for (k, s) in ["VINYL\nBRAKE", "ECHO", "BACK\nSPIN"].into_iter().enumerate() {
            m.texto(pos2(1186.0 + k as f32 * 33.0, 98.0), s, 11.0, if self.p.solta1 == k as u8 { ROSA } else { CINZA });
        }
        let r = caixa(1188.0, 126.0, 66.0, 226.0);
        let t = self.dedos.pega(id::SOLTA, r.expand2(vec2(10.0, 6.0)));
        let antes = self.p.solta1_pos;
        self.p.solta1_pos = if t.segura { ((t.pos.y - r.top()) / r.height() * 3.0).clamp(0.0, 2.0) as u8 } else { 0 };
        if antes > 0 && self.p.solta1_pos == 0 {
            self.limpa_tudo(RMX1000);
        }
        let pos = self.p.solta1_pos;
        m.cheio(r, 6.0, c(8, 9, 11));
        m.borda(r, 6.0, 2.0, CLARO);
        for k in 1..3 {
            let y = r.top() + (k as f32 + 0.5) * r.height() / 3.0;
            m.texto(pos2(r.center().x, y), if k == 1 { "LENTO" } else { "RÁPIDO" }, 11.0, CINZA);
        }
        let y = r.top() + 6.0 + pos as f32 * 74.0;
        m.degrade(&[pos2(1193.0, y), pos2(1249.0, y), pos2(1249.0, y + 66.0), pos2(1193.0, y + 66.0)], c(96, 106, 120), c(30, 34, 40));
        m.cheio(caixa(1196.0, y + 26.0, 50.0, 12.0), 3.0, if pos > 0 { VERMELHO } else { BRANCO });

        let r = [0.0, 1.0, 2.0].map(|k| caixa(1188.0, 430.0 + k * 42.0, 70.0, 36.0));
        self.alvo(m, r, f);
    }

    /// Pontinhos do X-PAD, acesos na zona do ritmo e perto do dedo.
    fn pontos(&self, m: &M, r: Rect, zona: Option<usize>, dedo: Option<Pos2>) {
        let (nx, ny) = (45, 13);
        let mut mesh = Mesh::default();
        for i in 0..nx {
            for j in 0..ny {
                let q = pos2(r.left() + (i as f32 + 0.5) * r.width() / nx as f32, r.top() + (j as f32 + 0.5) * r.height() / ny as f32);
                let aqui = zona == Some(i * 5 / nx);
                let perto = dedo.map_or(0.0, |d| (1.0 - d.distance(q) / 46.0).max(0.0));
                let col = if perto > 0.0 {
                    c((60.0 + 195.0 * perto) as u8, (165.0 + 90.0 * perto) as u8, 255)
                } else if aqui {
                    AZUL
                } else {
                    c(58, 66, 78)
                };
                mesh.add_colored_rect(m.r(Rect::from_center_size(q, Vec2::splat(3.4))), col);
            }
        }
        m.p.add(Shape::mesh(mesh));
    }

    /// SCENE FX: a roda grande, com os botões em volta e o knob no meio.
    fn cena(&mut self, m: &M, f: &Fora, pisca: bool) {
        let q = pos2(962.0, 248.0);
        let (fora, r1, r0) = (212.0, 200.0, 112.0);
        // Graus de cada efeito: subida em cima, quebra embaixo, da esquerda para a direita.
        let graus = |k: usize| if k < 5 { -150.0 + 30.0 * k as f32 } else { 150.0 - 30.0 * (k - 5) as f32 };

        // O knob do meio gira com o dedo em volta dele.
        let t = self.dedos.pega(id::RODA_KNOB, Rect::from_center_size(q, Vec2::splat(196.0)));
        let cena = &mut self.p.cenas[self.foco_cena];
        if t.segura && !t.apertou && t.pos.distance(q) > 12.0 && t.ant.distance(q) > 12.0 {
            let d = (t.pos - q).angle() - (t.ant - q).angle();
            let d = (d + PI).rem_euclid(TAU) - PI;
            cena.v = (cena.v + d / (1.5 * PI)).clamp(0.0, 1.0);
        }
        if t.apertou && self.dedos.curto.is_some_and(|(k, h)| k == id::RODA_KNOB && self.dedos.agora - h < 0.35) {
            self.p.cenas[self.foco_cena].v = 0.0;
            self.dedos.curto = None;
        }
        // Os botões da roda.
        let t = self.dedos.pega(id::RODA, Rect::from_center_size(q, Vec2::splat(fora * 2.0)));
        if t.apertou && (92.0..fora + 6.0).contains(&t.pos.distance(q)) {
            let g = (t.pos - q).angle().to_degrees();
            if let Some(k) = (0..10).find(|&k| (g - graus(k)).abs() < 15.0) {
                self.escolhe(0, k, f.misturar);
            }
        }

        m.texto(pos2(962.0, 16.0), "SCENE FX", 17.0, BRANCO);
        m.circ(q, fora + 5.0, Color32::from_black_alpha(140));
        m.disco(q, fora, c(178, 200, 224), c(122, 142, 166));
        m.disco(q, r1 + 2.0, c(24, 27, 32), c(16, 18, 22));
        for k in 0..12 {
            let a = (k as f32 * 30.0 + 15.0).to_radians();
            m.linha(polar(q, r0, a), polar(q, r1, a), 1.5, c(46, 52, 61));
        }
        for k in 0..10 {
            let cor = if k < 5 { ROSA } else { AZUL };
            let a = graus(k).to_radians();
            let on = self.p.cenas[k].on;
            let aceso = on && (self.foco_cena != k || pisca);
            if on {
                let g = 14.0f32.to_radians();
                m.setor(q, r0 + 2.0, r1 - 2.0, a - g, a + g, if aceso { cor } else { escurece(cor, 0.35) });
            }
            let giro = if k < 5 { a + PI / 2.0 } else { a - PI / 2.0 };
            m.texto_giro(polar(q, 158.0, a), CENA_NOMES[k], 15.0, if aceso { c(12, 14, 18) } else { cor }, giro);
        }
        m.disco(q, r0, c(40, 45, 53), c(22, 25, 30));
        m.texto(q - vec2(0.0, 97.0), "BUILD UP", 12.0, BRANCO);
        m.texto(q + vec2(0.0, 97.0), "BREAK DOWN", 12.0, BRANCO);
        let cor = if self.foco_cena < 5 { ROSA } else { AZUL };
        let cena = &mut self.p.cenas[self.foco_cena];
        m.escala(q, 80.0, 0.0, cena.v, if cena.on { cor } else { BRANCO }, true);
        m.knob(q, 64.0, cena.v);

        // ECHO TIME (SUB 1) e MODULATION (SUB 2) do efeito escolhido.
        let ruido = self.foco_cena == 2 || self.foco_cena == 4 || self.foco_cena == 9;
        let s1 = pos2(730.0, 470.0);
        self.dedos.gira(id::SUB1, s1, 46.0, &mut cena.s1, (0.0, 1.0), 0.5, false);
        m.texto(pos2(730.0, 412.0), if ruido { "LEVEL" } else { "ECHO TIME" }, 12.0, BRANCO);
        m.knobinho(s1, 30.0, cena.s1);
        let v = if ruido { format!("{:.0}%", cena.s1 * 100.0) } else { beats_label(tempo_cena(cena.s1)) };
        m.texto(pos2(730.0, 520.0), &v, 14.0, AZUL);
        m.linha(pos2(772.0, 470.0), pos2(790.0, 470.0), 2.0, CINZA);
        m.linha(pos2(790.0, 470.0), pos2(806.0, 446.0), 2.0, CINZA);
        let s2 = pos2(1138.0, 482.0);
        self.dedos.gira(id::SUB2, s2, 46.0, &mut cena.s2, (0.0, 1.0), 0.0, false);
        m.texto(pos2(1138.0, 430.0), "MODULATION", 12.0, BRANCO);
        m.anel(s2, 36.0, 4.0, AZUL_VIVO);
        m.knob(s2, 28.0, cena.s2);
        m.texto(pos2(1138.0, 532.0), &format!("{:.0}%", cena.s2 * 100.0), 14.0, AZUL);
    }

    // ------------------------------------------------------------------------------ IGNITE

    fn ignite(&mut self, m: &M, f: &Fora, cmd: &CmdTx) {
        let pisca = f.r.fase.fract() < 0.5;

        // Painel cinza-azulado com o recorte da tela.
        let (cima, baixo) = (c(74, 84, 98), c(48, 55, 66));
        let meio = c(68, 77, 90);
        m.degrade(&[pos2(8.0, 186.0), pos2(462.0, 186.0), pos2(462.0, 570.0), pos2(8.0, 570.0)], meio, baixo);
        m.degrade(&[pos2(462.0, 186.0), pos2(572.0, 98.0), pos2(1258.0, 98.0), pos2(1258.0, 186.0)], cima, meio);
        m.degrade(&[pos2(462.0, 186.0), pos2(1258.0, 186.0), pos2(1258.0, 570.0), pos2(462.0, 570.0)], meio, baixo);
        m.linha(pos2(8.0, 186.0), pos2(462.0, 186.0), 1.5, c(110, 122, 140));
        m.linha(pos2(462.0, 186.0), pos2(572.0, 98.0), 1.5, c(110, 122, 140));
        m.linha(pos2(572.0, 98.0), pos2(1258.0, 98.0), 1.5, c(110, 122, 140));

        // FX SOURCE.
        for (k, (nome, y)) in [("INPUT", 12.0), ("SMPLR", 112.0)].into_iter().enumerate() {
            let r = caixa(22.0, y, 56.0, 50.0);
            let v = if k == 0 { &mut self.p.musica2 } else { &mut self.p.bat2_fx };
            if self.dedos.pega(id::FONTE + k as u32, r.expand(5.0)).apertou {
                *v = !*v;
            }
            m.cheio(r, 5.0, ESCURO);
            m.borda(r.shrink(2.0), 5.0, 4.0, if *v { BRANCO } else { c(74, 82, 94) });
            m.texto(r.center(), nome, 12.0, if *v { BRANCO } else { CINZA });
        }
        m.texto(pos2(50.0, 87.0), "FX\nSOURCE", 11.0, BRANCO);

        self.visor(m, f);

        // BACK / BROWSE e o botão giratório: trocam o banco de sons.
        let bancos = self.bancos(f);
        let mut anda = 0i32;
        for (k, nome) in ["BACK", "BROWSE"].into_iter().enumerate() {
            let r = caixa(396.0 + k as f32 * 70.0, 14.0, 62.0, 36.0);
            let t = self.dedos.pega(id::BANCO + k as u32, r.expand(4.0));
            if t.apertou {
                anda = if k == 0 { -1 } else { 1 };
            }
            m.cheio(r, 4.0, if t.segura { c(92, 103, 119) } else { c(48, 55, 65) });
            m.texto(r.center(), nome, 13.0, BRANCO);
        }
        let q = pos2(428.0, 114.0);
        let t = self.dedos.pega(id::ENCODER, Rect::from_center_size(q, Vec2::splat(84.0)));
        if let Some(d) = self.dedos.v.iter_mut().find(|d| d.dono == Some(id::ENCODER)) {
            if d.novo {
                d.base = 0.0;
            }
            // Um banco a cada 28 pontos de arrasto.
            let n = ((d.pos.x - d.ini.x - d.pos.y + d.ini.y) / 28.0).trunc();
            anda += (n - d.base) as i32;
            d.base = n;
        }
        if anda != 0 {
            let i = bancos.iter().position(|b| *b == self.banco2).unwrap_or(0) as i32;
            let novo = bancos[(i + anda).rem_euclid(bancos.len() as i32) as usize];
            self.troca_banco(novo, f, cmd);
        }
        m.circ(q + vec2(0.0, 3.0), 38.0, Color32::from_black_alpha(130));
        for i in 0..24 {
            let a = TAU * i as f32 / 24.0;
            m.linha(polar(q, 31.0, a), polar(q, 36.0, a), 3.0, c(96, 106, 120));
        }
        m.disco(q, 31.0, if t.segura { c(120, 132, 150) } else { c(98, 109, 125) }, c(50, 57, 68));

        // Tempo: SYNC, AUTO, TAP e fase.
        for (k, (nome, x)) in [("SYNC", 594.0), ("AUTO", 662.0), ("TAP", 730.0)].into_iter().enumerate() {
            let r = caixa(x, 24.0, 60.0, 36.0);
            let t = self.dedos.pega([id::SYNC, id::AUTO, id::TAP][k], r.expand(4.0));
            if t.apertou {
                match k {
                    0 => {
                        self.automatico();
                        self.p.ajuste = 0.0;
                    }
                    1 => self.automatico(),
                    _ => self.tap(),
                }
            }
            let segue = self.p.bpm_manual <= 0.0;
            let on = match k {
                0 => segue && self.p.ajuste == 0.0,
                1 => segue,
                _ => t.segura,
            };
            m.cheio(r, 4.0, c(48, 55, 65));
            m.texto(r.center(), nome, 14.0, if on { ROSA } else { BRANCO });
        }
        m.texto(pos2(872.0, 12.0), "PHASE", 12.0, BRANCO);
        for (k, (nome, x, w)) in [("−", 808.0, 40.0), ("RESET", 852.0, 52.0), ("+", 908.0, 40.0)].into_iter().enumerate() {
            let r = caixa(x, 24.0, w, 36.0);
            let t = self.dedos.pega([id::MENOS, id::RESET, id::MAIS][k], r.expand(2.0));
            if t.apertou {
                self.p.ajuste = if k == 1 { 0.0 } else { self.p.ajuste + (k as f32 - 1.0) / 64.0 };
            }
            m.cheio(r, 4.0, if t.segura { c(92, 103, 119) } else { c(48, 55, 65) });
            if k == 1 {
                m.texto(r.center(), nome, 12.0, BRANCO);
            } else {
                m.sinal(r.center(), k == 2);
            }
        }
        self.alvo(m, [0.0, 1.0, 2.0].map(|k| caixa(962.0 + k * 64.0, 24.0, 60.0, 36.0)), f);

        // ECHO TIME.
        let q = pos2(1212.0, 50.0);
        let mut i = TEMPOS.iter().position(|t| *t >= self.p.eco - 1e-4).unwrap_or(3) as f32 / 5.0;
        // O knob anda solto e a posição cai na divisão mais próxima.
        if self.dedos.gira(id::SUB1, q, 42.0, &mut i, (0.0, 1.0), 0.6, false) {
            self.p.eco = TEMPOS[(i * 5.0).round() as usize];
        }
        self.p.bat2.eco = self.p.eco;
        let i = TEMPOS.iter().position(|t| *t == self.p.eco).unwrap_or(3);
        m.texto(pos2(1166.0, 80.0), "ECHO\nTIME", 11.0, BRANCO);
        for k in 0..6 {
            m.circ(polar(q, 34.0, angulo(k as f32 / 5.0)), 2.2, if k == i { AZUL } else { CINZA });
        }
        m.knob(q, 25.0, i as f32 / 5.0);
        m.texto(pos2(1212.0, 88.0), &beats_label(self.p.eco), 14.0, AZUL);

        self.bateria2(m, f, cmd);
        self.efeitos2(m, f, pisca);

        // RELEASE ECHO.
        let r = caixa(1166.0, 262.0, 88.0, 88.0);
        let t = self.dedos.pega(id::SOLTA, r.expand(4.0));
        let antes = self.p.solta2;
        self.p.solta2 = if !t.segura { 0 } else if self.mute2 { 2 } else { 1 };
        if antes > 0 && self.p.solta2 == 0 {
            self.limpa_tudo(IGNITE);
        }
        m.texto(pos2(1210.0, 246.0), "RELEASE ECHO", 12.0, BRANCO);
        m.cheio(r.translate(vec2(0.0, 3.0)), 6.0, Color32::from_black_alpha(110));
        m.cheio(r, 6.0, if t.segura { VERMELHO } else { c(20, 23, 27) });
        m.borda(r.shrink(2.0), 6.0, 4.0, CLARO);
        m.texto(r.center(), "RELEASE", 15.0, if t.segura { BRANCO } else { VERMELHO });
        m.linha(pos2(1210.0, 356.0), pos2(1210.0, 370.0), 2.0, CINZA);
        let r = caixa(1180.0, 376.0, 60.0, 28.0);
        if self.dedos.pega(id::SOLTA_TIPO, Rect::from_min_max(r.min - vec2(12.0, 4.0), r.max + vec2(12.0, 24.0))).apertou && self.p.solta2 == 0 {
            self.mute2 = !self.mute2;
        }
        m.cheio(r, 5.0, c(16, 18, 22));
        m.borda(r, 5.0, 1.5, c(90, 100, 115));
        let x = if self.mute2 { 1211.0 } else { 1183.0 };
        m.degrade(&[pos2(x, 379.0), pos2(x + 26.0, 379.0), pos2(x + 26.0, 401.0), pos2(x, 401.0)], c(130, 142, 160), c(70, 78, 92));
        m.texto(pos2(1186.0, 416.0), "DRY", 12.0, if self.mute2 { CINZA } else { BRANCO });
        m.texto(pos2(1236.0, 416.0), "MUTE", 12.0, if self.mute2 { BRANCO } else { CINZA });
    }

    /// Bancos à disposição da máquina 2: os 4 de fábrica e os samples da pessoa (de 4 em 4).
    fn bancos(&self, f: &Fora) -> Vec<usize> {
        let tem = |k: usize| f.samples.iter().skip(k * 4).take(4).any(|s| s.is_some());
        (0..BANCOS.len()).chain((0..2).filter(|&k| tem(k)).map(|k| BANCOS.len() + k)).collect()
    }

    fn troca_banco(&mut self, novo: usize, f: &Fora, cmd: &CmdTx) {
        let meu = novo.checked_sub(BANCOS.len());
        for som in 0..4 {
            let track = meu.and_then(|k| f.samples.get(k * 4 + som).cloned().flatten());
            if track.is_some() || self.banco2 >= BANCOS.len() {
                cmd.send(Cmd::RmxSom { maq: 1, som, track });
            }
        }
        self.banco2 = novo;
        if meu.is_none() {
            self.p.bat2.banco = novo as u8;
        }
    }

    fn nome_som(&self, som: usize, f: &Fora) -> String {
        match self.banco2.checked_sub(BANCOS.len()).and_then(|k| f.samples.get(k * 4 + som).cloned().flatten()) {
            Some(t) => t.title.to_uppercase(),
            None => NOMES[self.p.bat2.banco as usize % 4][som].into(),
        }
    }

    /// O visor: níveis, BPM, compasso, os quatro sons e o COLOR FX.
    fn visor(&self, m: &M, f: &Fora) {
        let r = caixa(100.0, 8.0, 272.0, 164.0);
        m.cheio(r, 5.0, c(4, 5, 7));
        m.borda(r, 5.0, 1.5, c(52, 59, 69));
        for (k, nome) in ["INPUT", "OUTPUT"].into_iter().enumerate() {
            let y = 16.0 + k as f32 * 13.0;
            m.cabe(pos2(108.0, y + 4.0), Align2::LEFT_CENTER, nome, 10.0, 40.0, CINZA);
            m.cheio(caixa(148.0, y, 80.0, 9.0), 1.0, c(34, 39, 46));
            let db = 20.0 * self.vu[k].max(1e-5).log10();
            let w = ((db + 30.0) / 33.0).clamp(0.0, 1.0) * 80.0;
            m.cheio(caixa(148.0, y, w, 9.0), 1.0, if db > 0.0 { LARANJA } else { c(80, 220, 70) });
        }
        m.cheio(caixa(236.0, 17.0, 42.0, 19.0), 3.0, c(44, 50, 60));
        m.texto(pos2(257.0, 26.5), if self.p.bpm_manual > 0.0 { "TAP" } else { "AUTO" }, 12.0, BRANCO);
        let bpm = if f.r.bpm > 0.0 { format!("{:.1}", f.r.bpm) } else { "---".into() };
        m.cabe(pos2(338.0, 26.0), Align2::RIGHT_CENTER, &bpm, 23.0, 56.0, BRANCO);
        m.texto(pos2(354.0, 30.0), "BPM", 10.0, CINZA);
        // Compasso: 4 tempos e o ponteiro.
        for k in 0..4 {
            let on = f.r.fase as usize % 4 == k;
            m.cheio(caixa(108.0 + k as f32 * 64.0, 46.0, 61.0, 9.0), 1.0, if on { AMBAR } else { c(44, 58, 104) });
        }
        m.linha(pos2(108.0 + f.r.fase * 64.0, 43.0), pos2(108.0 + f.r.fase * 64.0, 58.0), 2.0, BRANCO);
        let banco = if self.banco2 < BANCOS.len() { format!("BANCO {}", BANCOS[self.banco2]) } else { format!("MEUS SAMPLES {}", self.banco2 - BANCOS.len() + 1) };
        m.cabe(pos2(108.0, 68.0), Align2::LEFT_CENTER, &banco, 12.0, 250.0, CINZA);
        for k in 0..4 {
            let r = caixa(108.0, 77.0 + k as f32 * 22.5, 168.0, 20.0);
            let sel = self.p.bat2.sel as usize == k;
            m.cheio(r, 2.0, if sel { c(64, 74, 90) } else { c(30, 35, 42) });
            let l = caixa(r.left() + 3.0, r.top() + 3.0, 14.0, 14.0);
            let toca = f.r.tocando >> (4 + k) & 1 == 1;
            m.cheio(l, 1.0, if toca { BRANCO } else { c(12, 14, 17) });
            m.texto(l.center(), ["A", "B", "C", "D"][k], 11.0, if toca { ESCURO } else { BRANCO });
            let mudo = self.p.bat2.mudo[k];
            m.cabe(pos2(r.left() + 24.0, r.center().y), Align2::LEFT_CENTER, &self.nome_som(k, f), 13.0, 130.0, if mudo { c(100, 108, 118) } else { BRANCO });
            if f.r.gravados >> (4 + k) & 1 == 1 {
                m.circ(pos2(r.right() - 8.0, r.center().y), 3.5, VERMELHO);
            }
        }
        m.cheio(caixa(282.0, 77.0, 82.0, 87.5), 3.0, c(44, 50, 60));
        m.texto(pos2(323.0, 104.0), CORES[self.p.bat2.cor as usize % 6], 15.0, BRANCO);
        let v = self.p.bat2.cor_v;
        m.texto(pos2(323.0, 136.0), &format!("{:+.0}", v * 100.0), 20.0, if v == 0.0 { CINZA } else { AZUL });
    }

    /// SAMPLE ROLL, SAMPLE TRIGGER, COLOR FX e volume.
    fn bateria2(&mut self, m: &M, f: &Fora, cmd: &CmdTx) {
        m.texto(pos2(214.0, 206.0), "SAMPLE ROLL", 15.0, BRANCO);
        m.cheio(caixa(40.0, 220.0, 348.0, 122.0), 6.0, c(18, 21, 25));
        let mut rolls = if self.hold[1] { self.p.bat2.rolls } else { 0 };
        for k in 0..10 {
            let r = caixa(44.0 + (k % 5) as f32 * 68.0, 224.0 + (k / 5) as f32 * 57.0, 66.0, 55.0);
            let t = self.dedos.pega(id::GRADE + k as u32, r);
            if self.hold[1] {
                if t.apertou {
                    rolls ^= 1 << k;
                }
            } else if t.segura {
                rolls |= 1 << k;
            }
            let on = rolls >> k & 1 == 1;
            m.cheio(r, 2.0, if on { AZUL } else { c(66, 75, 88) });
            m.texto(r.center(), PASSO_NOMES[k], 17.0, if on { ESCURO } else { BRANCO });
        }
        self.p.bat2.rolls = rolls;

        let (o, h) = (pos2(104.0, 382.0), pos2(326.0, 382.0));
        let shift = self.over_hold(1, Rect::from_center_size(o, vec2(76.0, 62.0)), Rect::from_center_size(h, vec2(76.0, 62.0)));
        let pisca = f.r.fase.fract() < 0.5;
        for (k, q) in [o, h].into_iter().enumerate() {
            let on = if k == 0 { self.p.bat2.overdub } else { self.hold[1] };
            let cor = if k == 0 { VERMELHO } else { BRANCO };
            m.circ(q + vec2(0.0, 2.0), 27.0, Color32::from_black_alpha(110));
            m.disco(q, 25.0, if shift[k] { c(110, 122, 138) } else { c(58, 66, 77) }, c(26, 30, 36));
            if on {
                m.anel(q, 25.0, 3.0, if k == 1 || pisca { cor } else { escurece(cor, 0.5) });
            }
            m.circ(q, if on { 12.0 } else { 8.0 }, cor);
        }
        for (x, a, b) in [(168.0, "OVERDUB", "DELETE"), (268.0, "HOLD", "MUTE")] {
            m.texto(pos2(x, 373.0), a, 12.0, BRANCO);
            m.borda(caixa(x - 26.0, 382.0, 52.0, 17.0), 3.0, 1.2, CINZA);
            m.texto(pos2(x, 390.5), b, 11.0, BRANCO);
        }

        m.texto(pos2(214.0, 430.0), "SAMPLE TRIGGER", 15.0, BRANCO);
        for k in 0..4 {
            let r = caixa(40.0 + k as f32 * 88.0, 446.0, 82.0, 98.0);
            let t = self.dedos.pega(id::SOM + k as u32, r.expand(2.0));
            if t.apertou {
                self.som(1, k, shift, cmd);
            }
            let toca = f.r.tocando >> (4 + k) & 1 == 1;
            let mudo = self.p.bat2.mudo[k];
            m.cheio(r, 6.0, if t.segura || toca { c(150, 172, 198) } else { c(26, 30, 36) });
            m.borda(r.shrink(2.0), 6.0, 4.0, if mudo { c(92, 100, 112) } else if self.p.bat2.sel as usize == k { AZUL } else { BRANCO });
            let cor = if t.segura || toca { ESCURO } else { BRANCO };
            m.texto(r.min + vec2(14.0, 16.0), ["A", "B", "C", "D"][k], 15.0, cor);
            m.cabe(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, if mudo { "MUTE" } else { "" }, 12.0, 70.0, cor);
        }

        // COLOR FX: o seletor (tocar no nome) e o knob.
        let q = pos2(466.0, 262.0);
        // Só o seletor e os nomes em volta dele.
        let t = self.dedos.pega(id::COR, caixa(404.0, 206.0, 126.0, 92.0));
        let ang = |k: usize| (200.0 + 28.0 * k as f32).to_radians();
        if t.segura && t.pos.distance(q) > 14.0 {
            let a = (t.pos - q).angle().rem_euclid(TAU);
            let perto = |k: usize| ((a - ang(k) + PI).rem_euclid(TAU) - PI).abs();
            let k = (0..6).min_by(|&x, &y| perto(x).total_cmp(&perto(y))).unwrap_or(0);
            self.p.bat2.cor = k as u8;
        }
        let cor = self.p.bat2.cor as usize % 6;
        for k in 0..6 {
            let a = ang(k);
            m.linha(polar(q, 27.0, a), polar(q, 33.0, a), 2.0, if k == cor { AZUL } else { CINZA });
            let al = if k < 2 { Align2::RIGHT_CENTER } else if k > 3 { Align2::LEFT_CENTER } else { Align2::CENTER_BOTTOM };
            let desvio = match k {
                2 => vec2(-10.0, 2.0),
                3 => vec2(10.0, 2.0),
                _ => vec2(0.0, 0.0),
            };
            m.cabe(polar(q, 36.0, a) + desvio, al, CORES[k], 12.0, 48.0, if k == cor { BRANCO } else { c(176, 186, 200) });
        }
        m.knob(q, 24.0, (ang(cor) / PI - 0.75) / 1.5);
        m.linha(pos2(466.0, 294.0), pos2(466.0, 312.0), 2.0, CINZA);
        let q = pos2(466.0, 354.0);
        self.dedos.gira(id::COR_V, q, 46.0, &mut self.p.bat2.cor_v, (-1.0, 1.0), 0.0, true);
        let v = self.p.bat2.cor_v;
        m.escala(q, 38.0, 0.5, (v + 1.0) / 2.0, if v == 0.0 { BRANCO } else { AZUL }, true);
        m.knob(q, 30.0, (v + 1.0) / 2.0);
        m.texto(pos2(466.0, 412.0), "SAMPLER\nCOLOR FX", 12.0, BRANCO);
        let q = pos2(466.0, 484.0);
        self.dedos.gira(id::NIVEL, q, 46.0, &mut self.p.bat2.volume, (0.0, 1.0), 0.8, false);
        m.anel(q, 37.0, 4.5, AZUL_VIVO);
        m.knob(q, 30.0, self.p.bat2.volume);
        m.texto(pos2(466.0, 542.0), "SAMPLER\nVOLUME", 12.0, BRANCO);
        m.linha(pos2(552.0, 206.0), pos2(552.0, 556.0), 1.5, c(96, 107, 122));
    }

    /// LEVER FX e ISOLATE FX.
    fn efeitos2(&mut self, m: &M, f: &Fora, pisca: bool) {
        const X: [f32; 3] = [654.0, 850.0, 1046.0];
        m.texto(pos2(850.0, 112.0), "LEVER FX", 14.0, BRANCO);
        for k in 0..6 {
            let r = caixa(590.0 + k as f32 * 88.0, 124.0, 84.0, 40.0);
            if self.dedos.pega(id::ALAV + k as u32, r.expand2(vec2(2.0, 5.0))).apertou {
                self.escolhe(3, k, f.misturar);
            }
            let on = self.p.alav[k].on;
            m.botao(r, ALAV[k], 14.0, AMBAR, luz(on && (self.foco_alav != k || pisca)));
        }
        let q = pos2(1210.0, 148.0);
        self.dedos.gira(id::SUB2, q, 42.0, &mut self.p.alav[self.foco_alav].sub, (0.0, 1.0), 0.7, false);
        m.linha(pos2(1120.0, 144.0), pos2(1160.0, 144.0), 2.0, CINZA);
        m.knobinho(q, 25.0, self.p.alav[self.foco_alav].sub);
        m.texto(pos2(1210.0, 202.0), "SUB\nPARAMETER", 12.0, BRANCO);

        // Alavancas: em cima trava (HOLD), embaixo vale enquanto o dedo segura (ON).
        for (k, x) in X.into_iter().enumerate() {
            let r = caixa(x - 58.0, 200.0, 116.0, 106.0);
            let t = self.dedos.pega(id::ALAVANCA + k as u32, r.expand2(vec2(10.0, 12.0)));
            let baixo = t.pos.y > r.center().y;
            if t.apertou && !self.p.alav[self.foco_alav].on {
                // Puxou sem efeito escolhido: liga o último usado.
                self.escolhe(3, self.foco_alav, f.misturar);
            }
            let foco = self.foco_alav;
            if t.apertou && !baixo {
                self.trava[foco][k] = !self.trava[foco][k];
            }
            let puxa = t.segura && baixo;
            let on = self.trava[foco][k] || puxa;
            self.p.alav[foco].v[k] = on;
            let vale = on && self.p.alav[foco].on;

            m.texto(pos2(x, 190.0), "HOLD", 12.0, if self.trava[foco][k] { LARANJA } else { BRANCO });
            m.texto(pos2(x, 318.0), "ON", 12.0, if puxa { LARANJA } else { BRANCO });
            m.cheio(r, 7.0, c(12, 14, 17));
            m.borda(r, 7.0, 2.0, c(30, 35, 41));
            let y = if puxa { 34.0 } else if self.trava[foco][k] { 6.0 } else { 20.0 };
            let (a, b) = (r.left() + 10.0, r.right() - 10.0);
            let (y0, y1) = (r.top() + y, r.top() + y + 66.0);
            m.degrade(&[pos2(a, y0), pos2(b, y0), pos2(b, y1), pos2(a, y1)], c(74, 84, 97), c(24, 27, 32));
            m.cheio(caixa(a + 4.0, (y0 + y1) / 2.0 - 7.0, b - a - 8.0, 14.0), 2.0, if vale { c(255, 150, 70) } else { c(196, 78, 22) });
            m.linha(pos2(a + 4.0, (y0 + y1) / 2.0), pos2(b - 4.0, (y0 + y1) / 2.0), 2.0, if vale { c(255, 226, 190) } else { c(120, 44, 10) });

            m.texto(pos2(x, 346.0), FAIXA[k], 18.0, BRANCO);
            if k < 2 {
                m.linha(pos2(x + 40.0, 346.0), pos2(x + 156.0, 346.0), 2.0, CINZA);
            }
        }
        // ISOLATE FX.
        let iso = &mut self.p.iso2[self.foco_iso2];
        for (k, x) in X.into_iter().enumerate() {
            let q = pos2(x, 424.0);
            self.dedos.gira(id::FAIXA + k as u32, q, 64.0, &mut iso.v[k], (-1.0, 1.0), 0.0, true);
            let v = (iso.v[k] + 1.0) / 2.0;
            m.escala(q, 58.0, 0.5, v, if iso.on { AMBAR } else { BRANCO }, true);
            m.circ(q, 50.0, CLARO);
            m.knob(q, 46.0, v);
        }
        m.texto(pos2(850.0, 497.0), "ISOLATE FX", 15.0, BRANCO);
        for k in 0..6 {
            let r = caixa(590.0 + k as f32 * 88.0, 512.0, 84.0, 42.0);
            if self.dedos.pega(id::ISO + k as u32, r.expand2(vec2(2.0, 6.0))).apertou {
                self.escolhe(2, k, f.misturar);
            }
            let on = self.p.iso2[k].on;
            m.botao(r, ISO2[k], 13.0, AMBAR, luz(on && (self.foco_iso2 != k || pisca)));
        }
        let q = pos2(1210.0, 482.0);
        self.dedos.gira(id::TOM, q, 42.0, &mut self.p.iso2[self.foco_iso2].sub, (0.0, 1.0), 0.5, false);
        m.linha(pos2(1120.0, 532.0), pos2(1150.0, 532.0), 2.0, CINZA);
        m.linha(pos2(1150.0, 532.0), pos2(1172.0, 504.0), 2.0, CINZA);
        m.knobinho(q, 25.0, self.p.iso2[self.foco_iso2].sub);
        m.texto(pos2(1210.0, 536.0), "SUB\nPARAMETER", 12.0, BRANCO);
    }
}

impl DjOsApp {
    /// Tela da máquina aberta, com os dois decks da frente embaixo.
    pub(super) fn draw_rmx(&mut self, ui: &mut egui::Ui, p: &Painter, body: Rect, snap: &Snapshot, side: [usize; 2], tracks: &[Option<Arc<Track>>]) {
        let (misturar, samples) = {
            let a = self.app.lock();
            (a.settings.rmx_misturar, a.samples.clone())
        };
        let f = Fora { r: snap.rmx, lados: side, misturar, samples: &samples };
        if let Some(msg) = self.rmx.desenha(p, body, &f, &self.cmd) {
            self.app.lock().toast(msg);
        }
        let w = (body.width() - 4.0) / 2.0;
        for (k, &d) in side.iter().enumerate() {
            let r = Rect::from_min_size(pos2(body.left() + k as f32 * (w + 4.0), body.bottom() - 98.0), vec2(w, 98.0));
            self.draw_deck_panel(ui, p, r, d, tracks[d].clone(), &snap.decks[d], true, true);
        }
    }

    /// O conjunto das máquinas na barra de cima: EXT (liga e desliga), chama = IGNITE e raio =
    /// RMX 1000. Uma por vez: escolher uma tira a outra. A moldura fica da cor da que está na
    /// tela. Devolve o canto direito.
    pub(super) fn seletor_rmx(&mut self, ui: &egui::Ui, p: &Painter, x: f32, y: f32, na_frente: bool) -> f32 {
        let t = &self.rmx;
        let (aberta, maq, ext, ativa) = (na_frente && t.aberta, t.maq, t.ext, t.ativa());
        let clicou = |r: Rect, k: u8| ui.interact(r, ui.id().with(("rmx", k)), egui::Sense::click()).clicked();
        let fonte = |t: f32| FontId::new(t, FontFamily::Name(FONT_BOLD.into()));
        let todo = Rect::from_min_size(pos2(x, y), vec2(262.0, 26.0));
        let cor_de = |m: u8| if m == RMX1000 { AZUL } else { LARANJA };
        p.rect_filled(todo, 5.0, super::PANEL2);

        // EXT.
        let re = Rect::from_min_size(todo.min, vec2(44.0, 26.0));
        let q = re.center();
        p.circle_filled(q, 12.0, if ext { c(70, 80, 94) } else { c(20, 23, 28) });
        p.circle_stroke(q, 12.0, Stroke::new(1.5_f32, if ext { BRANCO } else { c(92, 100, 112) }));
        p.text(q, Align2::CENTER_CENTER, "EXT", fonte(11.0), if ext { BRANCO } else { CINZA });
        if clicou(re, 2) {
            self.rmx.ext = !ext;
        }

        for (k, m, w) in [(0, IGNITE, 98.0), (1, RMX1000, 118.0)] {
            let r = Rect::from_min_size(pos2(todo.left() + 45.0 + k as f32 * 99.0, todo.top()), vec2(w, 26.0));
            let na_tela = aberta && maq == m;
            // Aberta: a escolhida acesa e a outra apagada na cor dela. Em outra tela, claro.
            let cor = if na_tela { cor_de(m) } else if aberta { escurece(cor_de(m), 0.6) } else { BRANCO };
            if na_tela {
                p.rect_filled(r.shrink(1.0), 4.0, escurece(cor, 0.28));
            }
            let q = r.left_center() + vec2(16.0, 0.0);
            let v = |x: f32, y: f32| q + vec2(x, y);
            if m == RMX1000 {
                // Raio.
                p.add(Shape::convex_polygon(vec![v(2.5, -9.0), v(-5.5, 1.5), v(1.0, 1.5)], cor, Stroke::NONE));
                p.add(Shape::convex_polygon(vec![v(-2.5, 9.0), v(5.5, -1.5), v(-1.0, -1.5)], cor, Stroke::NONE));
            } else {
                // Chama.
                p.add(Shape::convex_polygon(vec![v(0.5, -9.5), v(4.5, -3.5), v(6.0, 2.0), v(4.0, 7.0), v(0.0, 9.0), v(-4.0, 7.0), v(-6.0, 2.0), v(-3.5, -3.0)], cor, Stroke::NONE));
                p.add(Shape::convex_polygon(vec![v(0.3, 0.0), v(2.8, 4.0), v(0.0, 7.5), v(-2.8, 4.0)], super::PANEL2, Stroke::NONE));
            }
            p.text(pos2(q.x + 14.0, r.center().y), Align2::LEFT_CENTER, if m == RMX1000 { "RMX 1000" } else { "IGNITE" }, fonte(15.0), cor);
            // Mexendo no som com a tela fechada: luz no canto.
            if !aberta && maq == m && ativa {
                p.circle_filled(r.right_top() + vec2(-6.0, 6.0), 4.0, cor_de(m));
            }
            if clicou(r, m) {
                let mut a = self.app.lock();
                if a.settings_ui.is_some() {
                    crate::settings::close(&mut a);
                }
                a.big_browser = false;
                // Tocar na que está na tela volta para os decks.
                self.rmx.aberta = !na_tela;
                self.rmx.troca(m);
            }
        }
        p.rect_stroke(todo.shrink(0.5), 5.0, Stroke::new(if aberta { 2.0_f32 } else { 1.0 }, if aberta { cor_de(maq) } else { c(70, 78, 90) }));
        todo.right()
    }

    /// Só para as fotos no PC.
    #[cfg(not(target_os = "android"))]
    pub(super) fn abre_rmx(&mut self, maq: u8) {
        self.rmx.troca(maq);
        self.rmx.aberta = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tela sem janela: manda toques (nas medidas do desenho) e desenha um quadro.
    struct Banca {
        ctx: egui::Context,
        t: Tela,
        cmd: CmdTx,
        rx: rtrb::Consumer<Cmd>,
        hora: f64,
        misturar: bool,
    }

    const AREA: Rect = Rect { min: pos2(8.0, 40.0), max: pos2(1272.0, 716.0) };

    impl Banca {
        fn new(maq: u8, misturar: bool) -> Self {
            let (tx, rx) = rtrb::RingBuffer::new(256);
            let ctx = egui::Context::default();
            super::super::principal::install_fonts(&ctx);
            let mut b = Self { ctx, t: Tela { aberta: true, maq, ..Default::default() }, cmd: CmdTx::new(tx), rx, hora: 0.0, misturar };
            b.quadro(&[]);
            b
        }
        fn quadro(&mut self, ev: &[(u64, egui::TouchPhase, f32, f32)]) {
            self.hora += 1.0;
            self.quadro_em(ev, self.hora);
        }
        fn quadro_em(&mut self, ev: &[(u64, egui::TouchPhase, f32, f32)], hora: f64) {
            self.hora = hora;
            let events = ev
                .iter()
                .map(|&(id, phase, x, y)| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: AREA.min + vec2(x, y), force: None })
                .collect();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0))), time: Some(hora), events, ..Default::default() };
            let (t, cmd, misturar) = (&mut self.t, &self.cmd, self.misturar);
            let _ = self.ctx.run(input, |ctx| {
                let p = ctx.layer_painter(egui::LayerId::background());
                let f = Fora { r: Retrato::default(), lados: [0, 1], misturar, samples: &[] };
                t.desenha(&p, AREA, &f, cmd);
            });
            self.t.passo(true, self.misturar, 0.0, &self.cmd);
        }
        fn toca(&mut self, x: f32, y: f32) {
            self.quadro(&[(1, S, x, y)]);
            self.quadro(&[(1, E, x, y)]);
        }
        /// O último `Params` que chegou ao motor.
        fn ultimo(&mut self) -> Option<Params> {
            let mut u = None;
            while let Ok(c) = self.rx.pop() {
                if let Cmd::Rmx(p) = c {
                    u = Some(p);
                }
            }
            u
        }
    }
    use egui::TouchPhase::{End as E, Move as MV, Start as S};

    fn ligados<X: Efeito>(v: &[X]) -> Vec<usize> {
        (0..v.len()).filter(|&i| v[i].on()).collect()
    }

    #[test]
    fn um_efeito_por_vez_troca_e_mantem_o_knob() {
        let mut b = Banca::new(RMX1000, false);
        b.toca(245.0, 146.0); // ISOLATOR
        b.quadro(&[(1, S, 178.0, 236.0)]);
        b.quadro(&[(1, MV, 178.0, 151.0)]);
        b.quadro(&[(1, E, 178.0, 151.0)]);
        let p = b.ultimo().unwrap();
        assert_eq!(ligados(&p.iso1), [0]);
        assert!((p.iso1[0].v[0] - 1.0).abs() < 1e-3, "85 pontos para cima = meio curso: {}", p.iso1[0].v[0]);
        b.toca(315.0, 146.0); // CUT/ADD
        let p = b.ultimo().unwrap();
        assert_eq!(ligados(&p.iso1), [1]);
        assert_eq!(p.iso1[1].v, p.iso1[0].v);
        b.toca(315.0, 146.0);
        assert!(ligados(&b.ultimo().unwrap().iso1).is_empty());
    }

    #[test]
    fn misturando_o_segundo_entra_no_zero_e_o_primeiro_fica() {
        let mut b = Banca::new(IGNITE, true);
        b.toca(632.0, 530.0); // TAPE ECHO
        b.quadro(&[(1, S, 654.0, 424.0)]);
        b.quadro(&[(1, MV, 700.0, 424.0)]);
        b.quadro(&[(1, E, 700.0, 424.0)]);
        b.toca(808.0, 530.0); // DRIVE
        let p = b.ultimo().unwrap();
        assert_eq!(ligados(&p.iso2), [0, 2]);
        assert!(p.iso2[0].v[0] > 0.4 && p.iso2[2].v == [0.0; 3]);
        // Desligar a opção deixa só o que o knob controla.
        b.misturar = false;
        b.quadro(&[]);
        assert_eq!(ligados(&b.ultimo().unwrap().iso2), [2]);
    }

    /// Nada desta máquina ligado no que foi para o motor.
    fn parada(p: &Params, maq: u8) -> bool {
        if maq == RMX1000 {
            !algum(&p.cenas) && !algum(&p.iso1) && p.roll == 0.0 && p.bat1.rolls == 0 && !p.bat1.overdub && p.solta1_pos == 0 && p.musica1 && p.entrada == 1.0 && p.saida == 1.0
        } else {
            !algum(&p.iso2) && !algum(&p.alav) && p.bat2.rolls == 0 && !p.bat2.overdub && p.solta2 == 0 && p.musica2
        }
    }

    #[test]
    fn uma_maquina_por_vez_mesmo_misturando() {
        for misturar in [false, true] {
            let mut b = Banca::new(RMX1000, misturar);
            b.toca(962.0, 90.0); // NOISE, no alto da roda
            b.toca(60.0, 146.0); // INPUT desligado
            let p = b.ultimo().unwrap();
            assert!(ligados(&p.cenas) == [2] && !p.musica1);
            b.t.troca(IGNITE);
            b.toca(632.0, 530.0);
            let p = b.ultimo().unwrap();
            assert!(parada(&p, RMX1000) && ligados(&p.iso2) == [0], "{p:?}");
            b.t.troca(RMX1000);
            b.quadro(&[]);
            assert!(parada(&b.ultimo().unwrap(), IGNITE));
        }
    }

    #[test]
    fn tela_fechada_sem_efeito_dorme() {
        let mut b = Banca::new(IGNITE, false);
        assert_eq!(b.ultimo().unwrap().usa, 2);
        b.toca(720.0, 530.0);
        b.t.aberta = false;
        b.quadro(&[]);
        assert_eq!(b.ultimo().unwrap().usa, 2, "efeito ligado continua com a tela fechada");
        b.t.limpa_tudo(IGNITE);
        b.quadro(&[]);
        assert_eq!(b.ultimo().unwrap().usa, 0);
    }

    #[test]
    fn ext_desligado_deixa_a_musica_passar_e_volta_como_estava() {
        let mut b = Banca::new(RMX1000, false);
        b.toca(245.0, 146.0);
        b.toca(60.0, 146.0);
        b.t.ext = false;
        b.quadro(&[]);
        let p = b.ultimo().unwrap();
        assert!(parada(&p, RMX1000) && parada(&p, IGNITE));
        b.t.ext = true;
        b.quadro(&[]);
        assert_eq!(ligados(&b.ultimo().unwrap().iso1), [0]);
    }

    #[test]
    fn dois_dedos_em_dois_knobs() {
        let mut b = Banca::new(RMX1000, false);
        b.toca(245.0, 146.0);
        b.quadro(&[(1, S, 178.0, 236.0), (2, S, 602.0, 236.0)]);
        b.quadro(&[(1, MV, 178.0, 196.0), (2, MV, 602.0, 276.0)]);
        let p = b.ultimo().unwrap();
        assert!(p.iso1[0].v[0] > 0.3 && p.iso1[0].v[2] < -0.3 && p.iso1[0].v[1] == 0.0, "{:?}", p.iso1[0].v);
    }

    #[test]
    fn dois_toques_voltam_o_knob_ao_meio() {
        let mut b = Banca::new(RMX1000, false);
        b.t.p.iso1[0].v[1] = 0.7;
        b.quadro_em(&[(1, S, 390.0, 236.0)], 10.0);
        b.quadro_em(&[(1, E, 390.0, 236.0)], 10.05);
        assert_eq!(b.t.p.iso1[0].v[1], 0.7, "um toque só não mexe");
        b.quadro_em(&[(1, S, 390.0, 236.0)], 10.2);
        assert_eq!(b.t.p.iso1[0].v[1], 0.0);
    }

    #[test]
    fn a_roda_gira_com_o_dedo() {
        let mut b = Banca::new(RMX1000, false);
        b.toca(862.0, 134.0); // ECHO
        let q = pos2(962.0, 248.0);
        b.quadro(&[(1, S, q.x - 50.0, q.y)]);
        for g in (190..=270).step_by(10) {
            let a = (g as f32).to_radians();
            b.quadro(&[(1, MV, q.x + 50.0 * a.cos(), q.y + 50.0 * a.sin())]);
        }
        let p = b.ultimo().unwrap();
        assert_eq!(ligados(&p.cenas), [1]);
        assert!((p.cenas[1].v - 90.0 / 270.0).abs() < 0.01, "um quarto de volta: {}", p.cenas[1].v);
    }

    #[test]
    fn soltar_o_release_desliga_tudo() {
        let mut b = Banca::new(IGNITE, false);
        b.toca(632.0, 530.0);
        b.quadro(&[(1, S, 1210.0, 306.0)]);
        assert_eq!(b.ultimo().unwrap().solta2, 1);
        b.quadro(&[(1, E, 1210.0, 306.0)]);
        let p = b.ultimo().unwrap();
        assert!(p.solta2 == 0 && ligados(&p.iso2).is_empty());

        let mut b = Banca::new(RMX1000, false);
        b.toca(245.0, 146.0);
        b.quadro(&[(1, S, 1220.0, 340.0)]);
        assert_eq!(b.ultimo().unwrap().solta1_pos, 2);
        b.quadro(&[(1, MV, 1220.0, 240.0)]);
        assert_eq!(b.ultimo().unwrap().solta1_pos, 1);
        b.quadro(&[(1, E, 1220.0, 240.0)]);
        let p = b.ultimo().unwrap();
        assert!(p.solta1_pos == 0 && ligados(&p.iso1).is_empty());
    }

    #[test]
    fn alavanca_segura_ou_trava() {
        let mut b = Banca::new(IGNITE, false);
        b.quadro(&[(1, S, 654.0, 290.0)]); // embaixo: ON enquanto segura (e liga o ECHO)
        let p = b.ultimo().unwrap();
        assert!(p.alav[0].on && p.alav[0].v == [true, false, false]);
        b.quadro(&[(1, E, 654.0, 290.0)]);
        assert_eq!(b.ultimo().unwrap().alav[0].v, [false; 3]);
        b.toca(850.0, 220.0); // em cima: HOLD
        assert_eq!(b.ultimo().unwrap().alav[0].v, [false, true, false]);
        b.toca(850.0, 220.0);
        assert_eq!(b.ultimo().unwrap().alav[0].v, [false; 3]);
    }

    #[test]
    fn roll_so_enquanto_segura_e_hold_trava() {
        let mut b = Banca::new(IGNITE, false);
        b.quadro(&[(1, S, 77.0, 250.0), (2, S, 145.0, 250.0)]);
        assert_eq!(b.ultimo().unwrap().bat2.rolls, 0b11);
        b.quadro(&[(1, E, 77.0, 250.0), (2, E, 145.0, 250.0)]);
        assert_eq!(b.ultimo().unwrap().bat2.rolls, 0);
        b.toca(326.0, 382.0); // HOLD
        b.toca(77.0, 250.0);
        assert_eq!(b.ultimo().unwrap().bat2.rolls, 1);
        b.toca(326.0, 382.0);
        assert_eq!(b.ultimo().unwrap().bat2.rolls, 0);
    }

    #[test]
    fn sair_da_tela_com_o_dedo_no_release_solta() {
        let mut b = Banca::new(RMX1000, false);
        b.quadro(&[(1, S, 1220.0, 340.0)]);
        assert_eq!(b.ultimo().unwrap().solta1_pos, 2);
        b.t.passo(false, false, 0.0, &b.cmd);
        assert_eq!(b.ultimo().unwrap().solta1_pos, 0);
    }

    #[test]
    fn processador_no_limite_solta_os_efeitos() {
        let mut b = Banca::new(IGNITE, false);
        b.toca(720.0, 530.0);
        b.t.carga = 97.0;
        assert!(b.t.alivia().is_none(), "um pico só não desliga");
        b.t.carga = 50.0;
        assert!(b.t.alivia().is_none());
        b.t.carga = 97.0;
        assert!(b.t.alivia().is_none());
        assert!(b.t.alivia().is_some());
        b.quadro(&[]);
        assert!(parada(&b.ultimo().unwrap(), IGNITE));
    }

    #[test]
    fn processador_cheio_nao_aceita_mais_efeito() {
        let mut b = Banca::new(IGNITE, true);
        b.ultimo();
        b.t.carga = 80.0;
        b.toca(720.0, 530.0); // REVERB passaria do limite
        assert!(b.ultimo().is_none());
        b.t.carga = 40.0;
        b.toca(720.0, 530.0);
        assert_eq!(ligados(&b.ultimo().unwrap().iso2), [1]);
    }
}
