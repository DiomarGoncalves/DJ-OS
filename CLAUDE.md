# Regras do projeto DJ OS

## Branch `android-central`: o DJ OS Android (separado da main)

Este branch tem tudo da `main` (o DJ OS do Linux) **mais** a pasta `android/`, que só existe aqui:
o app Android para central multimídia de carro. Decisão do Diomar (2026-12-13): a `main` não
recebe o Android; ele vive neste branch.

- Na máquina dele: `dj-os/` fica na `main` (Linux) e `dj-os-android-central/` é um `git worktree`
  deste branch. Mexer no Android = abrir `dj-os-android-central/`; não trocar de branch no `dj-os/`
  (ao voltar para a `main` a pasta `android/` some do disco).
- O que tem: `android/dj-os-android/` (o app; regras próprias em `android/dj-os-android/CLAUDE.md`,
  leia antes de mexer), `android/GUIA-CENTRAL-MULTIMIDIA.md` (guia público),
  `android/ferramentas/` (logo de boot), `android/teste-central/` (app de teste do áudio/USB).
- Versões: tags `android-v<versão>` no GitHub Releases com `dj-os-android-<versão>.apk` e `.sha256`;
  o que mudou fica em `android/dj-os-android/VERSOES.md` (versão também em `apk/build.gradle.kts`).
  As tags `v0.1.x` são do Linux, não misturar.
- O app Android é uma **cópia separada** do código do Linux: correção num não vai sozinha para o
  outro. A `main` pode entrar aqui por merge (não mexe em `android/`); daqui para a `main`, nada.

## Mudou o som, testa o som (regra do Diomar, 2026-11-15)

Os pocos do show de 13/11 vieram de uma atualização do motor que deixou o deck parado 30× mais
lento no notebook velho (números denormais). Antes não acontecia. Por isso, **toda mudança no
motor de áudio** (`src/engine/`, `src/pw_out.rs`, efeitos, keylock, leitura da música em
`analise/src/track.rs`) só vai para firmware depois de:

1. `cargo test --release` passar inteiro, incluindo `som_aguenta_o_show` (mede a média de cada
   situação do show: tocando, com efeitos, keylock, parado com a cauda dos efeitos),
   `sem_rajadas_no_bloco` (o pior bloco, não a média: trabalho em rajadas estala mesmo com média
   baixa), `sem_estalos_nos_efeitos_e_comandos` e `master_no_maximo_nao_distorce`. Se a mudança cria
   uma situação nova (efeito novo, modo novo), ela entra nesses testes. Com o PC ocupado (jogo,
   navegador) o limite absoluto de `som_aguenta_o_show` pode falhar rodando junto com os outros
   testes: rode-o sozinho.
2. O mesmo teste imitando o notebook velho:
   `ferramentas/lento.sh cargo test --release -p dj-os som_aguenta_o_show -- --nocapture`.
3. Comparar os tempos com os de antes da mudança e anotar no commit. Se piorou, explicar por quê.
4. Mudança que altera o som em si: WAVs de antes e depois para ele ouvir.
5. Mudança grande no motor: `sessao_longa_de_mixagem` (normal e com lento.sh), que mistura por
   vários minutos com a tela travando e conta estalos, blocos lentos e o limitador.

Medidas de referência (2026-11-15, PC de desenvolvimento / imitando o notebook velho), por bloco
de 10,7 ms: tocando 0,04 / 0,20 ms; com EQ, filtro e efeito 0,10 / 0,35 ms; keylock com pitch
0,67 / 1,48 ms; parado 0,05 / 0,15 ms. Desde 02/12 `som_aguenta_o_show` mede o processador da
thread (não conta a espera); com lento.sh, o relógio. Medidas de 02/12 (PC ocupado com outros
programas, então mais altas): tocando 0,10 / 0,34; efeitos 0,18 / 0,76; keylock 1,0 / 3,3;
parado 0,11 / 0,33 ms. Pior bloco de 128 quadros (`picos_por_bloco`): keylock 0,4 ms, efeitos
0,3 ms.
