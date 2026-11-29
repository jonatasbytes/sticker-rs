# Criador de Figurinhas

App desktop em Rust (egui) que transforma imagens em figurinhas de WhatsApp.

## Rodar

Precisa do Rust (https://rustup.rs) e de um compilador C (para a libwebp):
no Windows, "Build Tools do Visual Studio"; no macOS, `xcode-select --install`;
no Linux, `build-essential`.

    cargo test
    cargo run --release -p figurinhas

## Usar

0. Escolha o tipo: **Estáticas** ou **Animadas** (um pack não mistura os dois).
1. Arraste imagens para a janela. Animadas aceitam GIF e WebP animado.
2. Escolha "Imagem inteira" ou "Preencher"; arraste para mover, role para zoom.
3. Exporte:
   - `.wastickers`: pack de 3 a 30 figurinhas. Passe para o celular e abra em um
     app compatível (ex.: Sticker Maker).
   - `.mp4`: só no modo Animadas; 512x512, até 10 s, para apps que só importam
     vídeo (ex.: o app FOSS "Stickers" de lolocomotive). Precisa do `ffmpeg` no PATH.
   - `.webp`: arquivos 512x512 de até 100 KB. No WhatsApp Web/Desktop, tente pela
     opção de criar figurinha. Anexar como documento envia um arquivo comum.

## Converter direto (sem editar)

Na janela, o botão **⚡ Converter arquivos direto** pede as imagens/GIFs e uma pasta
e salva tudo como `.webp` 512x512, sem passar pelo editor:

- GIF e WebP animado viram figurinha animada (até 500 KB e 10 s); o resto, estática (até 100 KB).
- "Preencher" corta as sobras para ocupar o quadrado (padrão: imagem inteira).
- "GIF como imagem parada" usa só o primeiro quadro.
- "Animadas em MP4" salva as animadas como `.mp4` (precisa do `ffmpeg`), sem transparência (fundo branco).

## Estrutura

- `core/`: imagem, WebP e pack (sem interface).
- `app/`: interface egui.

Animadas: 512x512, até 500 KB e 10 s; o que passar de 10 s é cortado.

Ainda não há: entrada de vídeo (MP4), remoção de fundo, envio direto.
