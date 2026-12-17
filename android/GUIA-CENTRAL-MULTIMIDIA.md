# Central multimídia barata como aparelho de DJ

Guia para transformar uma central multimídia chinesa de carro (Android, tela de toque) num
aparelho de DJ com o **DJ OS Android** e uma controladora USB. Sai bem mais barato que um
notebook ou um aparelho all-in-one, e liga direto no programa de DJ, sem tela do Android.

Testado numa central **iMotor TP100 (RK3326)** de 9" (1280×720) com a **Pioneer DDJ-REV1**.
Outras centrais com Android 10 ou mais novo e USB host devem rodar o app. As partes marcadas
com **(iMotor)** dependem do firmware da iMotor (o mais comum nas centrais baratas) e podem não
existir na sua.

## Antes de comprar: a ficha técnica costuma ser falsa

Essas centrais costumam mentir nas especificações. A testada era anunciada com **8 núcleos, 4 GB
de RAM e Android 13**, e a tela "Sobre" do aparelho mostrava o mesmo. O hardware real é
**4 núcleos, 2 GB e Android 11**. O DJ OS roda bem assim (4 decks com a REV1, sem falhas no som),
mas confira a sua antes de prometer coisa para cliente. Com o ADB ligado (veja abaixo), no PC:

```sh
adb shell nproc                                  # núcleos de verdade
adb shell grep MemTotal /proc/meminfo            # memória de verdade (2 GB ≈ 1.970.000 kB)
adb shell getprop ro.build.version.release       # versão real do Android
adb shell getprop ro.board.platform              # processador (rk3326, por exemplo)
```

Se veio diferente do anúncio, abra reclamação na loja: é propaganda enganosa.

## O que precisa

- A central (com tela de toque e USB) e uma fonte 12 V para ligá-la fora do carro.
- A controladora USB (a DDJ-REV1 já vem mapeada; outras em `dj-os-android/mapeamentos/`).
- Pendrive ou HD com as músicas (NTFS, exFAT ou FAT32).
- Um PC com o `adb` (Android platform-tools) na mesma rede Wi-Fi da central, só para instalar.
- O app: baixe o `dj-os-android-VERSÃO.apk` em
  [Releases](https://github.com/DiomarGoncalves/DJ-OS/releases) (as versões do Android têm a tag
  `android-v...`). Quem quiser compilar: `dj-os-android/construir.sh` (precisa do Rust com o alvo
  `armv7-linux-androideabi` e do Android SDK com o NDK 27).

## 1. Guardar o Android de fábrica (faça primeiro)

Antes de mexer em qualquer coisa, deixe num pendrive o firmware oficial da sua central (pacote
de atualização do fabricante). Com ele, o modo de recuperação reinstala tudo de fábrica. Nada
deste guia grava em partição de sistema, mas é a garantia de que dá para voltar.

## 2. Ligar o ADB e instalar o app

1. Na central: **Configurações → Sobre → toque 7 vezes em "Número da versão"** (libera as opções
   do desenvolvedor). Em **Opções do desenvolvedor**, ligue **Depuração sem fio**.
2. Em "Parear dispositivo com código", anote o IP, a porta e o código. No PC:
   ```sh
   adb pair IP:PORTA_DE_PAREAMENTO        # digite o código
   adb connect IP:PORTA_DA_DEPURACAO
   adb install -r dj-os-android-VERSÃO.apk
   ```
3. Para não precisar parear de novo a cada vez que a central liga (a porta muda), deixe o ADB
   fixo na porta 5555:
   ```sh
   adb shell setprop persist.adb.tcp.port 5555
   ```
   Depois disso, `adb connect IP:5555` funciona sempre.

Abra o DJ OS, ligue a controladora na USB e espete o pendrive. O som sai pela placa da
controladora (master e fone); sem ela, sai pelo som da central.

## 3. Modo DJ: ligar direto no DJ OS e tirar o resto

No DJ OS: **CONFIG → SISTEMA → Modo da central** (toque duas vezes para confirmar).

- O DJ OS vira a **tela inicial**: a central liga direto nele, e se ele fechar, volta sozinho.
- Desliga os apps que não servem para DJ (GPS, câmera de ré, rádio, vídeo, navegador, Google,
  teclado do Google...). Eles continuam instalados, só não rodam nem aparecem. Na central
  testada sobrou cerca de 1,2 GB de memória livre.
- Ficam: som, Bluetooth, Wi-Fi, ventilador, volante e o teclado simples do Android (o DJ OS tem
  teclado próprio).
- O mesmo botão faz o caminho de volta (**modo multimídia**): reativa os apps e devolve a tela
  do Android. Para voltar ao modo DJ, abra o DJ OS pelo ícone e toque no botão de novo.

A lista de apps fica em `dj-os-android/src/modo.rs` (`DESATIVAR`). Se a sua central tiver
outros apps, ajuste ali. **(iMotor)** O botão usa o serviço root `messi` do firmware da iMotor.
Sem ele, dá para fazer o mesmo pelo PC, que não precisa de root:

```sh
adb shell pm disable-user --user 0 NOME.DO.APP          # um por app (pm enable NOME volta)
adb shell cmd package set-home-activity com.djos.android/.DjOsActivity
```

## 4. Logo de quando liga (iMotor)

A central mostra duas imagens ao ligar: a logo do carro (escolhida no app de logo) e a animação
do Android. As duas ficam na partição `/bootlogo`, sem assinatura, e dá para trocar sem mexer no
firmware:

1. No PC, gere os arquivos com a sua logo (fundo preto fica melhor):
   ```sh
   python3 ferramentas/logo_boot.py minha-logo.png saida/      # 1280x720; outra tela: ... 1024 600
   ```
2. Copie para a central (precisa de root; **(iMotor)** o serviço `autorun` roda um script como
   root):
   ```sh
   adb shell mkdir -p /data/local/tmp/djos-logo /data/local/tmp/ar/imotor
   adb push saida/* /data/local/tmp/djos-logo/
   adb push ferramentas/instalar-logo.sh /data/local/tmp/ar/imotor/autorun.sh
   adb shell 'setprop persist.sys.storage /data/local/tmp/ar; setprop ctl.start autorun'
   adb shell cat /data/local/tmp/root.out        # tem que terminar com FIM
   ```
   O script guarda a logo original em `/data/local/tmp/djos-logo/backup` antes de trocar.
3. Para voltar à logo de fábrica: escolha uma logo de novo no app de logo da central e apague
   `/bootlogo/config/bootanimation.zip`.

Onde fica cada coisa (para quem quiser entender): `/bootlogo/config/logo_data/logo_WxH.ppm` é a
logo do Android (pixels BGR), `uboot_logo_WxH_90.ppm` é a do u-boot (RGB, girada 90°), e o
`bootanimation` da iMotor procura `/bootlogo/config/bootanimation.zip` antes da animação padrão.

## 5. Ajustes da iMotor que ajudam

- **Luz colorida dos botões físicos** (fica trocando de cor):
  ```sh
  adb shell content insert --uri content://isettings/global --bind name:s:colorful_light_enabled --bind value:s:0
  ```
  (`value:s:1` liga de novo.) Tem que ser `insert`; o `update` não grava nesse provedor.
- **Pastas que o Android cria no pendrive/HD** (Android, LOST.DIR, Movies, Music, Pictures...):
  o Android cria sozinho ao montar. O DJ OS esconde todas, e as de mídia só aparecem se tiverem
  música dentro.

## 6. Celular no deck pelo Bluetooth (iMotor)

Pareie o celular no Bluetooth da central e escolha o deck em **CONFIG → CELULAR**. O som do
celular entra num deck do DJ OS, com efeitos e mixer. Isso usa um ajudante root pelo serviço
`messi` da iMotor (detalhes em `dj-os-android/CLAUDE.md`). A central só **recebe** Bluetooth:
mandar o som para uma caixa Bluetooth não dá com o Android de fábrica.

## 7. Usando pela tela de toque

Tudo dá para fazer pela controladora, mas a tela também responde ao toque. O que pouca gente
descobre sozinho:

**Tela principal**

| Onde tocar | O que faz |
|---|---|
| Faixinha da música inteira (em cima de cada deck) | Tocar ou arrastar pula para aquele ponto. No deck que está no ar (tocando, com fader e crossfader abertos) fica travado, para um toque sem querer não estragar o set |
| Waveform grande (a que rola) | Cada toque troca o zoom |
| **TOM** no cartão do deck | Iguala o tom ao do outro deck; de novo, volta ao original |
| Caixa do **BPM** | Abre a grade de batidas: ÷2, ×2, ×2/3 (funk que sai 86 em vez de 130), ×1,5, ajuste fino, TAP e **BATIDA AQUI** (pare em cima do bumbo e toque) |
| Barra de cima | BROWSER e CONFIG funcionam como abas; ● GRAVAR grava o set; AUTOMIX; BT (desligado → master → retorno) |

**Browser**

| Onde tocar | O que faz |
|---|---|
| Pasta | Um toque abre/fecha as subpastas |
| Música | Um toque seleciona; **dois toques carregam no primeiro deck parado** |
| Deck lá embaixo | Carrega nele a música selecionada (deck tocando não carrega) |
| **Nº / Música / BPM / Tom** (cabeçalho) | Ordena: crescente → decrescente → normal. A coluna Nº aparece em playlist baixada com número na frente (01, 02...) |
| **FILTRO** | Todas → não tocadas → BPM do que toca → tom que combina |
| 🔍 **PESQUISAR** | Pesquisa com o teclado do DJ OS |
| **Segurar** uma música | Ouvir no fone, pôr na fila, fila + automix, copiar para a memória interna, apagar (dois toques). Se a música já está na memória interna: **tirar da memória interna** (dois toques) no lugar de copiar/apagar |
| **Segurar** uma pasta | Pasta inteira na fila ou no automix; pasta inteira para a memória interna (ou tirar a pasta de lá, com dois toques). A cópia leva junto a análise já feita (BPM, tom, cues) |
| Faixa de prévia (embaixo) | ▶ OUVIR toca a música selecionada **só no fone**, a partir de 12 s; tocar na waveform dela pula a pré-escuta. Escolheu outra música, a anterior para |
| **▶ Automix · fila (N)** (no topo das pastas, com o automix ligado) | A fila do automix como uma pasta. Segurar a pasta: **limpar a fila** (dois toques). Segurar uma música: tirar da fila |
| Setas **▲▼** ao lado das músicas da fila | Um toque sobe ou desce uma posição; segurar nas setas e arrastar leva a música para onde soltar (a linha laranja mostra onde ela entra) |

**CONFIG**: a barra da direita rola a lista (toque ou arraste); opções perigosas pedem um segundo
toque para confirmar.

**Volume igual entre as músicas**: ligue **CONFIG → ÁUDIO → Ganho automático**. Cada música é
medida na análise e entra no mesmo nível (aparece "AG −3.2 dB" ao lado do pitch); o TRIM fica no
meio e só ajusta por cima, como num mixer com CDJ.


- Faça um teste longo em casa (2 horas tocando, com a controladora e o pendrive do evento).
- Deixe a central ventilada: no case, deixe espaço atrás do dissipador.
- Leve o pendrive com o firmware oficial.

## O que não deu (para não perder tempo)

- **Trocar o Android por um Linux só de DJ** na central testada: o segundo sistema (slot B) não
  inicia o kernel, e o bootloader não atende pela USB, nem com cabo A-A, hub ou 5 V externos.
  Só seria possível abrindo a central (modo maskrom da Rockchip).
- **Firmware modificado pelo pendrive**: o modo de recuperação só aceita pacote assinado pelo
  fabricante.

Detalhes técnicos de tudo isso: `../docs/desenvolvimento/central-rk3326.md`.
