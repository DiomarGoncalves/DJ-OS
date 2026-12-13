//! Keylock: muda o andamento sem mudar o tom (WSOLA).
//!
//! A música é tocada em pedaços curtos ("grãos" de ~43 ms) na velocidade normal, com janela e
//! sobreposição de 50%. O andamento vem de onde cada grão começa: a posição do deck, que anda
//! na velocidade do pitch. Para não dar falha, cada grão novo é ajustado (até ±11 ms) para o ponto
//! em que mais se parece com a continuação do grão anterior. A busca usa o sinal reduzido
//! (1 a cada 8 amostras) para ficar leve numa máquina antiga.
//!
//! O trabalho é espalhado: a busca do próximo grão é feita aos poucos durante o grão atual (um
//! pedaço a cada amostra), e cada amostra de saída é montada na hora a partir dos dois grãos que
//! se sobrepõem. Antes tudo isso caía numa amostra só a cada 1024 e, com os dois decks no mesmo
//! bloco, o bloco demorava 10× a média (no notebook velho, mais que o tempo do bloco: estalo).

use crate::track::Track;

/// Tamanho do grão e do passo (em amostras de saída).
const N: usize = 2048;
const H: usize = N / 2;
/// Busca do encaixe: ±512 amostras da música, de 4 em 4.
const SEARCH: i64 = 512;
const SEARCH_STEP: i64 = 4;
const CANDS: usize = (2 * SEARCH / SEARCH_STEP + 1) as usize;
/// Depois de um salto (loop, hot cue, beat jump), busca curta perto do lugar novo.
const SEARCH_SALTO: i64 = 128;
const DECIM: usize = 8;

/// Um grão: onde começa na música e o passo de leitura.
#[derive(Clone, Copy)]
struct Grao {
    start: f64,
    ratio: f64,
}

pub struct Keylock {
    window: Vec<f32>,
    /// Posição dentro do passo atual (0..H).
    idx: usize,
    /// Grão que está entrando (lido de `idx`) e o que está saindo (lido de `idx + H`).
    cur: Option<Grao>,
    prev: Option<Grao>,
    /// Continuação do grão atual (reduzida), que o próximo grão deve imitar.
    target: Vec<f32>,
    /// Busca em andamento: onde o deck deve estar no próximo grão, o próximo candidato e o melhor.
    previsto: f64,
    cand: usize,
    best: (f32, f64),
}

impl Keylock {
    pub fn new() -> Self {
        // Hann periódica: com 50% de sobreposição as janelas somam exatamente 1.
        let window = (0..N).map(|n| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * n as f32 / N as f32).cos()).collect();
        Self { window, idx: 0, cur: None, prev: None, target: vec![0.0; H / DECIM], previsto: 0.0, cand: CANDS, best: (f32::MIN, 0.0) }
    }

    /// Recomeça (depois de carregar música, ou ao voltar a usar o keylock). O primeiro grão
    /// continua de onde o som já está, sem subir do silêncio.
    pub fn reset(&mut self) {
        self.cur = None;
        self.prev = None;
        self.idx = 0;
        self.cand = CANDS;
    }

    #[inline]
    fn mono(t: &Track, pos: f64) -> f32 {
        let (l, r) = t.sample(pos);
        l + r
    }

    /// Nota de um candidato a início do próximo grão: parecença com a continuação do atual.
    fn nota(&self, t: &Track, s: f64, step: f64) -> f32 {
        let (mut xy, mut yy) = (0.0f32, 1e-9f32);
        for (k, x) in self.target.iter().enumerate() {
            let y = Self::mono(t, s + k as f64 * step);
            xy += x * y;
            yy += y * y;
        }
        xy / yy.sqrt()
    }

    /// Começa a busca do próximo grão: guarda a continuação do grão atual e onde o deck deve estar.
    fn comeca_busca(&mut self, t: &Track, g: Grao, previsto: f64) {
        let cont = g.start + H as f64 * g.ratio;
        let step = g.ratio * DECIM as f64;
        for (k, v) in self.target.iter_mut().enumerate() {
            *v = Self::mono(t, cont + k as f64 * step);
        }
        self.previsto = previsto;
        self.cand = 0;
        self.best = (f32::MIN, previsto);
    }

    /// Avalia mais um pedaço dos candidatos, o suficiente para terminar até o fim do passo.
    fn anda_busca(&mut self, t: &Track, ratio: f64) {
        let ate = ((self.idx + 1) * CANDS).div_ceil(H).min(CANDS);
        let step = ratio * DECIM as f64;
        while self.cand < ate {
            let s = self.previsto + (self.cand as i64 * SEARCH_STEP - SEARCH) as f64;
            let n = self.nota(t, s, step);
            if n > self.best.0 {
                self.best = (n, s);
            }
            self.cand += 1;
        }
    }

    /// Busca curta e imediata (depois de um salto: raro).
    fn busca_curta(&self, t: &Track, perto: f64, ratio: f64) -> f64 {
        let step = ratio * DECIM as f64;
        let mut best = (f32::MIN, perto);
        let mut d = -SEARCH_SALTO;
        while d <= SEARCH_SALTO {
            let s = perto + d as f64;
            let n = self.nota(t, s, step);
            if n > best.0 {
                best = (n, s);
            }
            d += SEARCH_STEP;
        }
        best.1
    }

    /// Próxima amostra de saída. `pos` é a posição atual do deck (em quadros da música),
    /// `ratio` = passo de leitura dos grãos (o tom) e `passo` = quanto o deck anda por amostra.
    #[inline]
    pub fn next(&mut self, t: &Track, pos: f64, ratio: f64, passo: f64) -> (f32, f32) {
        if self.cur.is_none() {
            // Começo: um grão "anterior" que termina exatamente onde o som está, para a soma das
            // janelas dar 1 desde a primeira amostra.
            let g = Grao { start: pos, ratio };
            self.prev = Some(Grao { start: pos - H as f64 * ratio, ratio });
            self.cur = Some(g);
            self.idx = 0;
            self.comeca_busca(t, g, pos + H as f64 * passo);
        } else if self.idx == 0 {
            // Grão novo: o encontrado pela busca, se o deck está onde se esperava; depois de um
            // salto (loop, hot cue), perto do lugar novo.
            let start = if self.cand >= CANDS && (pos - self.previsto).abs() < (SEARCH / 2) as f64 {
                self.best.1
            } else {
                self.busca_curta(t, pos, ratio)
            };
            let g = Grao { start, ratio };
            self.prev = self.cur;
            self.cur = Some(g);
            self.comeca_busca(t, g, pos + H as f64 * passo);
        }
        self.anda_busca(t, ratio);
        let i = self.idx;
        let (mut l, mut r) = (0.0f32, 0.0f32);
        if let Some(g) = self.cur {
            let (a, b) = t.sample(g.start + i as f64 * g.ratio);
            let w = self.window[i];
            l += a * w;
            r += b * w;
        }
        if let Some(g) = self.prev {
            let (a, b) = t.sample(g.start + (i + H) as f64 * g.ratio);
            let w = self.window[i + H];
            l += a * w;
            r += b * w;
        }
        self.idx += 1;
        if self.idx == H {
            self.idx = 0;
        }
        (l, r)
    }
}
