# Estudo do áudio: VirtualDJ × DJ OS (trim, master, fone, efeitos)

Data: 2026-12-02. Nada aqui foi medido no VirtualDJ ainda: o que está em "Fatos" vem de arquivos
que existem no SSD ou do nosso código; o resto é hipótese, com teste para decidir.

## 1. O que há no SSD (fatos e limites)

- Em `/mnt/Dados/apps/Diomar-Files/VirtualDJ/` há só o `virtualdj.exe`, o instalador e dois mapas de
  controladora (XML). **Não há manual, `settings.xml` nem pasta de dados.** Então não dá para ler
  "configurações acessíveis" desse disco; elas só existem depois do programa instalado e usado.
- Não abri o `.exe` para extrair o motor de áudio: engenharia reversa de um programa fechado para
  copiar o algoritmo não é o caminho, e o comportamento audível dá para medir de fora (seção 5).
- O mapa `Pioneer DDJ-REV1 - mapa ddjrev1 virtual dj.xml` mostra **quais ações o VirtualDJ expõe**:
  `master_volume`, `gain` (trim), `headphone_volume`, `headphone_mix`, `pfl` (cue de fone). Ou seja,
  o botão MASTER da controladora vira **uma ação de software** (`master_volume`); trim idem (`gain`).
  Isso é fato do mapa; o que cada ação faz por dentro não está lá.

## 2. Por que o master máximo soa limpo e o trim alto distorce (hipóteses)

Caminho típico de qualquer mixer digital: faixa → **trim** → EQ/filtro/efeitos → fader do canal →
crossfader → **soma** → **master** → (limitador) → conversor da placa → analógico.

| # | Hipótese | Explicação | Como se distingue |
|---|----------|------------|-------------------|
| H1 | Limitador no master | O master vem depois da soma e antes de um limitador; subir o master só empurra o limitador (som alto, sem corte duro). Trim vem antes do EQ e da soma, e se o canal passa de 0 dBFS num ponto de precisão fixa/clip por canal, corta duro. | T1 e T2 |
| H2 | O master "máximo" não passa de 0 dB | A curva do master pode terminar em ganho unitário (ou perto), e a sensação de "bem alto" é só a música já masterizada quente. Trim, ao contrário, dá ganho positivo de verdade, então estoura. | T3 (curva de ganho em dB) |
| H3 | Ganho acontece depois do conversor | Se parte do volume fosse no hardware (analógico) ele não distorceria como digital. Pelo mapa, o master da REV1 é MIDI → software, então é improvável, mas só a medida confirma. | T4 (gravação digital × loopback analógico) |
| H4 | Soma de canais | Duas músicas quentes somadas passam de 0 dBFS no master; "trim alto" parece culpado, mas é a soma. | T5 |

H1 e H2 podem valer juntas. Não afirmo qual é a verdadeira.

## 3. Testes práticos (no VirtualDJ, Windows ou como você tiver)

Material: um WAV de seno de 1 kHz a −18 dBFS, 20 s, e como gravar a saída (a gravação do próprio
VirtualDJ ou loopback). Rode `ferramentas/medir-ganho.py gravacao.wav 1000 -18` em cada gravação:
mostra pico, ganho em dB, distorção por harmônica e se o topo ficou achatado.

- **T1 (limitador):** seno em −3 dBFS, master do meio ao máximo. Se o pico trava em ~−0,2 a −1 dBFS
  e as harmônicas ímpares (3ª, 5ª) sobem pouco → limitador (H1). Se o topo fica achatado e a 3ª
  harmônica sobe forte → corte duro, sem limitador.
- **T2 (onde o clip acontece):** mesmo som final, dois jeitos: (a) trim no máximo e master baixo,
  (b) trim no meio e master alto, com o mesmo nível de saída. Se (a) distorce e (b) não, o limite
  está **antes** da soma/master (H1 confirmada na parte do canal).
- **T3 (curva):** seno −18 dBFS; botão em 0, 25, 50, 75, 100% (trim, depois master); anote o ganho em
  dB de cada ponto. Dá a curva real para comparar com `trim_gain` (0…+9 dB) e `master_gain`
  (0…+6 dB) do nosso motor. Se o master termina em 0 dB, H2.
- **T4 (analógico):** repita T1 gravando pela saída analógica da controladora numa entrada de outra
  placa. Se só o analógico distorce no master máximo, o limite é do hardware.
- **T5 (soma):** os dois decks com o seno, cada um em −6 dBFS, faders abertos; veja o pico no master.

Cuidado nas gravações: desligue AutoGain, EQ e efeitos, e use 24 bits.

## 4. Como o nosso motor está hoje (fatos, `src/engine/`)

- Tudo em `f32` do começo ao fim, então **nada corta no trim nem no EQ**: o excesso só aparece no master.
- Trim: 0 a +9 dB, mais o ganho automático por loudness, antes dos efeitos e do EQ (`deck.rs:113`, `:934`).
- EQ de 3 bandas com até +6 dB por banda, filtro e fader (`deck.rs:channel`).
- Soma dos decks com o crossfader, depois **master 0…+6 dB**, depois **limitador com olhar à frente
  (teto −0,2 dBFS) e soft clip** (`mod.rs:469-472`). O fone tem o mesmo limitador, separado.
- Fone: cue é a soma dos decks com CUE **antes do fader**; mistura com o master por `hp_mix`.
- Efeitos (eco, reverb): **send em paralelo** — saída = seco + molhado (`fx.rs:345`, `:358`). O seco
  não abaixa, então o volume **sobe** com a força do efeito (até +0,6 de ganho no molhado do eco).

Consequência: no nosso programa a "distorção por trim alto" não existe como corte duro; o que o DJ
ouve quando exagera é o limitador trabalhando (som achatado, bombeando), não um clip. Isso é bom,
mas a sensação de "trim e master se comportam diferente" depende de saber como o VirtualDJ faz (T1–T5).

## 5. Proposta para o DJ OS (a decidir depois dos testes)

Nada disso mexe no motor ainda; qualquer mudança segue as regras do `CLAUDE.md` (teste de som,
`lento.sh`, WAVs antes/depois, opção desligada de fábrica quando muda o som).

1. **Medir antes (barato):** rodar T3 no nosso motor com o mesmo script e conferir as curvas.
2. **Indicador de ganho por canal**: avisar quando o canal passa de −1 dBFS *depois* do trim+EQ
   (hoje só o master mostra "LIM"). Custo desprezível: já existe o `peak` por deck.
3. **Compensação de volume nos efeitos**: abater o seco em proporção ao molhado (ex.: `dry = 1 − 0,3·lvl`)
   para o efeito não subir o volume de saída. Muda o som → opção, e testar com WAVs.
4. **Limitador com pico real (inter-sample)**: sobreamostrar 2× só dentro do limitador para o DAC não
   passar do teto. Custo medido antes de aceitar (regra do `som_aguenta_o_show` e `lento.sh`).
5. **Folga (headroom) no barramento**: manter o master em 0 dB nominal e deixar o +6 dB só como
   "boost" visível, se T2/T3 mostrarem que o VirtualDJ não passa de 0 dB.
6. **Baixa latência e PC modesto**: manter o que já temos (PipeWire direto, blocos pequenos, `sem_denormais`,
   sem alocação no callback, fila `rtrb`); todo processamento novo só por canal ativo e com o teste de
   tempo por bloco de 10,7 ms comparando com as medidas de referência do `CLAUDE.md`.

## 6. O que falta para fechar

- Rodar T1–T5 no VirtualDJ (uma sessão de ~30 min com o seno e a gravação).
- Se quiser ver as opções do VirtualDJ (limitador, saídas, headphone), exportar `settings.xml` da pasta
  de dados dele depois de instalado e configurado: `Documents\VirtualDJ` no Windows.
