# Telas de efeito estilo RMX (pesquisa e primeira versão: 2026-12-29)

Pedido do Diomar: duas telas de efeito no DJ OS, abertas por botões na barra de cima, com os
controles funcionando igual aos aparelhos de verdade. Fontes: manual do RMX-1000 (Pioneer, pág.
11-17), manual do RMX-IGNITE (AlphaTheta, pág. 12-44 e 62), vídeos do YouTube h5WKVj64XjY
(RMX-1000) e AflENSjG5GM (IGNITE), reel DhgdXnlR3Mr (app Android de outra pessoa com as duas telas).

Caminho do som (IGNITE, pág. 62): entrada + sampler → efeitos por faixa → release echo → saída.
As chaves FX SOURCE dizem se a música e/ou o sampler passam pelos efeitos. Entre Isolate e Lever, a
ordem depende do escolhido por último. No DJ OS: depois da soma dos decks, antes do volume do
master e do limitador. BPM: usar o do deck que manda (já temos a grade), com TAP e ajuste de fase.

## Tela 1: RMX-1000

**SCENE FX** (knob grande; no mínimo = som original; SUB 1 e SUB 2 por efeito)

| Efeito | Knob grande | SUB 1 | SUB 2 |
|---|---|---|---|
| BPF ECHO (subida) | corte do passa-faixa (somado ao original) | tempo do eco | modulação |
| ECHO (subida) | original x eco | tempo do eco | corte do filtro |
| NOISE (subida) | corte do filtro do ruído | volume do ruído | modulação |
| SPIRAL UP | tempo do spiral | tempo do eco | quanto o tom sobe |
| REVERB UP | quantidade | quantidade | corte do passa-alta |
| HPF ECHO (quebra) | corte do passa-alta | tempo do eco | modulação |
| LPF ECHO (quebra) | corte do passa-baixa | tempo do eco | modulação |
| CRUSH ECHO (quebra) | quanto esmaga | tempo do eco | modulação |
| SPIRAL DOWN | tempo do spiral | tempo do eco | quanto o tom desce |
| REVERB DOWN | quantidade | quantidade | corte do passa-baixa |

NOISE soa mesmo com INPUT e X-PAD desligados.

**ISOLATE FX** (LOW, MID, HI; centro = sem efeito; esquerda / direita)

- ISOLATOR: volume da faixa.
- CUT / ADD. CUT: LOW = volume do bumbo detectado; MID = passa-alta no resto; HI = passa-baixa no
  resto. ADD: eco de 1/8 de batida na faixa.
- TRANS / ROLL: corta no ritmo / repete no ritmo (a posição do knob escolhe a divisão, 1/1 a 1/8).
- GATE / DRIVE: só passa o que está acima do limite / distorção.

**X-PAD FX**: ROLL, KICK, SNARE, CLAP, HI HAT. Botão toca na hora; o dedo na faixa repete em 1/8, 1/4,
1/2, 1/1, 2/1. HOLD mantém depois de soltar. OVERDUB grava 4 batidas em loop e vai somando;
OVERDUB + botão apaga aquele som, HOLD + botão silencia. PITCH e LEVEL. 4 bancos de 4 sons.

**RELEASE FX** (alavanca): VINYL BRAKE, ECHO, BACK SPIN, com 2 posições (lenta e rápida). Ao voltar a
alavanca, desliga também tudo que estava ligado nas outras seções.

**QUANTIZE, NUDGE -/+, AUTO, TAP, volume de entrada e saída.**

## Tela 2: RMX-IGNITE

**LEVER FX** (alavancas LOW, MID, HI: para baixo = enquanto segura, para cima = travado; 1 SUB)

- ECHO, REVERB, JUGGLE (atrasa 1/2 batida), REVERSE (ao contrário, ciclo de 1 batida): SUB = mistura.
- SOLO: só sai a faixa puxada; SUB = mistura e eco das faixas mudas.
- STRETCH: estica o som em ciclo de 1 compasso; SUB = velocidade.

**ISOLATE FX** (knobs LOW, MID, HI; centro = sem efeito)

- TAPE ECHO, REVERB, DRIVE: esquerda = abaixa a faixa até sumir; direita = efeito. SUB = repetição /
  tamanho / tipo da distorção. No TAPE ECHO, mexer no tempo muda o tom do eco (fita).
- FILTER: esquerda = passa-baixa, direita = passa-alta; SUB = ressonância.
- DUCKER: volume em ciclo de 1 batida; esquerda guarda a 2ª metade, direita a 1ª; SUB = curva.
- RHYTHM: rearruma o som em ciclo de 1 compasso; o knob escolhe o padrão; SUB = duração.

**SAMPLER**: 4 pads; SAMPLE ROLL com 10 divisões; mais de uma junto = GROOVE ROLL (acentos no volume);
HOLD e OVERDUB como no RMX-1000. COLOR FX (1 knob): ECHO, SPACE, FILTER, PITCH (±1 oitava), DECAY,
SWING. Pad pode ser 1 toque ou loop.

**RELEASE ECHO** (botão grande, enquanto segura): corta o som com efeito e deixa o eco. DRY = a música
sem efeito continua; MUTE = silêncio até soltar. Ao soltar, desliga efeitos e sampler.

**ECHO TIME**: 1/16 a 1/1, vale para todos os ecos.

## Conferido na central

- Toque: goodix-ts, 16 posições e até 10 dedos no driver. O egui trata um dedo só nos botões: as
  telas precisam ler `Event::Touch` por dedo.
- Folga do motor (CLAUDE.md): 10,7 ms por bloco; pior caso medido 7,81 ms (keylock com pitch).
  Sobram ~2,9 ms nesse caso: medir cada efeito novo na central com o keylock ligado.
- Não dito nos manuais: curvas, frequências de corte, padrões do RHYTHM. Acertar de ouvido.

## Como ficou no DJ OS

- **Uma máquina por vez**, como no app do vídeo: o conjunto EXT / chama (IGNITE) / raio (RMX 1000) na
  barra de cima. Escolher uma desliga tudo da outra. EXT desligado: a música passa direto e os
  controles ficam como estavam. Tocar na que está na tela volta para os decks.
- **Misturar efeitos** (CONFIG, desligado de fábrica): desligado, um efeito por seção (Scene, Isolate,
  Lever). Ligado, o novo entra junto com o knob no zero; o que pisca é o que o knob controla.
- Dois toques num knob voltam ao repouso. Os de dois lados seguram no meio.
- Soltar o RELEASE desliga os efeitos e a bateria e **volta os knobs ao repouso** (no aparelho de
  verdade o knob fica girado; na tela, voltar evita um susto no próximo efeito).
- MASTER / DECK / DECK: onde a máquina entra.
- IGNITE: BACK, BROWSE e o botão giratório trocam o banco; os samples do DJ OS (pasta `samples`)
  aparecem como bancos "MEUS SAMPLES".
- Do app do vídeo ficaram de fora: KICK ROLL e SHORTCUT.

Ideias para depois (Diomar, 29/12): COLOR FX por canal à escolha (hoje é o filtro) e separação da
música em 3 partes (voz, batida, resto).
