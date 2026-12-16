# Guía de VGET

Todas las opciones, teclas y detalles. Para instalarlo o compilarlo, mira el
[README](../README.md).

## Herramientas (yt-dlp, FFmpeg, Deno)

Al abrir vget se revisan las herramientas, con una tarjeta de carga (Esc la
deja seguir en segundo plano). Si falta alguna o salió una versión nueva, se
descarga sola, se verifica su SHA-256 y reemplaza a la anterior. Las versiones
instaladas se ven en Ajustes (S).
Nunca se usan las del sistema (PATH).

Carpeta de herramientas:

- Linux: `~/.local/share/vget/tools` (o `$XDG_DATA_HOME/vget/tools`)
- macOS: `~/Library/Application Support/vget/tools`
- Windows: `%LOCALAPPDATA%\vget\tools`
- Otra carpeta: variable `VGET_TOOLS_DIR`

Origen de cada una (siempre la última versión):

- yt-dlp: releases de github.com/yt-dlp/yt-dlp (`SHA2-256SUMS`)
- Deno: releases de github.com/denoland/deno (`.sha256sum`)
- FFmpeg y FFprobe, Linux y Windows: rama estable más nueva de FFmpeg-Builds (`checksums.sha256`)
- FFmpeg y FFprobe, macOS: ffmpeg.martin-riedl.de (`.sha256`)

Sin conexión se usan las versiones instaladas y se avisa que no se pudo
confirmar si son las últimas.

Revisar y actualizar sin abrir la interfaz:

    cargo run --release -- tools

## Cómo se usa

1. Pega un enlace y presiona Enter: yt-dlp lo analiza.
2. Elige qué descargar:
   - Título (nombre del archivo, sin emojis) y video o solo audio.
   - Calidad: mejor disponible (llega a 4320p/8K si el video lo tiene), hasta
     4320p/2160p/1440p/1080p/720p/480p, **un solo archivo con video y audio**
     (sin que FFmpeg tenga que unir nada; más rápido pero suele ser de menor
     calidad, a veces solo 360p) o **Elegir streams exactos…** (stream de video
     y de audio por separado; el video elegido también se puede convertir).
   - Formato: automático, MP4, MKV, MOV, AVI o WebM. MOV, WebM y AVI los
     convierte vget al terminar: copia las pistas que el formato acepta y
     recodifica solo las demás.
   - Códec de video: cualquiera, H.264, VP9 o AV1 tal como los da el sitio, o
     **convertir con FFmpeg** a H.264, H.265 (HEVC) o AV1 al terminar la descarga.
     "Convertir con" elige quién lo hace:
     - el procesador (CPU), con calidad (1 a 51, 22 por defecto) y velocidad (rápida,
       equilibrada o mejor compresión);
     - la GPU, si FFmpeg la detecta, con su calidad: NVIDIA NVENC (Linux y
       Windows), AMD AMF (Windows), VAAPI para AMD e Intel en Linux (prueba
       cada `/dev/dri/renderD*` y usa el primero que codifique) y Apple
       VideoToolbox en macOS (H.264 y H.265; calidad constante, en Mac con
       Apple Silicon). Los H.265 en MP4 se marcan `hvc1` para que los abran
       QuickTime y el iPhone.
       La GPU intenta leer (decodificar) el original; si no puede, vget
       reintenta solo leyéndolo con el procesador.
     Al convertir aparece **Fotogramas**: siempre constantes (CFR), los mismos
     del original o a 23.976, 24, 25, 29.97, 30, 50, 59.94, 60, 119.88 o
     120 fps (las de NTSC como fracción exacta, por ejemplo 30000/1001); los MP4 llevan el índice al
     inicio (`+faststart`). Sin convertir, los fotogramas quedan como los da
     el sitio. Las combinaciones
     imposibles (por ejemplo H.265 en WebM) aparecen deshabilitadas con el
     motivo. Al terminar, vget revisa el archivo con ffprobe y anota si quedó
     con fotogramas constantes (CFR) o variables (VFR).
   - **Archivo final**: dice de qué códecs sale el archivo, en qué formato
     termina y si algo se convierte con FFmpeg (⟳) o queda tal como se
     descarga (✓).
   - Solo audio: formato (MP3, M4A, Opus, FLAC, WAV u original) y bitrate.
   - **Fotos de TikTok e Instagram**: se guardan como `01.jpg`, `02.jpg`… en su
     propia carpeta. En TikTok se elige fotos, fotos y música, o solo música. En
     Instagram, si la publicación mezcla fotos y videos, se bajan todos en orden
     (los videos a 720p por lo general). yt-dlp no soporta fotos: vget las lee de
     la página, así que puede dejar de funcionar si el sitio la cambia.
   - **Historias de Facebook** (`facebook.com/stories/…`): solo con sesión. Con
     el enlace de una se bajan todas las de esa persona, fotos y videos, en orden
     (`01.mp4`, `02.jpg`…). Los videos van en su mejor calidad (video y sonido
     por separado, unidos con FFmpeg sin recodificar) o en el MP4 H.264
     compatible. Duran 24 horas. yt-dlp no las soporta: vget las lee de la página.
   - **Historias de Instagram** (`instagram.com/stories/usuario/…` o
     `/stories/highlights/…`): solo con sesión. Todas las de esa persona, o las de
     la historia destacada, fotos y videos. yt-dlp solo da los videos: vget lee
     también las fotos de la respuesta de Instagram.
   - Si un sitio pide iniciar sesión, con **Automático** (lo que viene de
     fábrica) vget busca tu sesión de ese sitio en los navegadores instalados y
     reintenta solo. Lee las cookies con rookie, solo las de ese sitio, y se las
     pasa a yt-dlp en un archivo temporal que se borra al terminar.
   - Si no la encuentra, lo dice: Enter abre la lista de navegadores y, al
     elegir el tuyo, lo guarda y reintenta el enlace. Un navegador elegido se usa
     siempre, en todos los sitios; **Ninguno** no usa ninguna sesión. Si
     acabas de iniciar sesión, cierra el navegador y vuelve a abrirlo.
   - En Windows, Chrome y Edge bloquean sus cookies mientras están abiertos:
     vget pide cerrarlos (no los cierra él). Desde Chrome 130, además, solo se
     leen abriendo vget como administrador; Firefox no tiene ese límite.
   - En macOS, la primera vez el sistema pregunta si vget puede usar la clave
     del navegador en el Llavero; elige «Permitir siempre». Para Safari, la
     terminal necesita «Acceso total al disco».
   - Pista de audio, grabar un directo desde el inicio y **Recorte**
     (inicio, fin y corte preciso o rápido).
   - Carpeta y, en **Opciones avanzadas**: subtítulos, capítulos,
     SponsorBlock, archivos extra, nombre de archivo, metadatos, conexiones,
     referer y user agent.
   - **Listas de reproducción y canales**: con un enlace de video dentro de una
     lista se elige "Solo este video" o "Toda la lista". En una lista, la fila
     **Videos** abre un selector con todos sus videos (número, título,
     duración y vistas) para marcar cuáles bajar: Espacio marca y baja,
     Shift+↑↓ marca un tramo, a/n/i todos, ninguno o invertir, / busca por
     título, canal o número, s ordena (más vistos, más largos, más cortos,
     por título) y Esc deshace. Arriba, un mapa de la lista muestra qué tramos
     se van a bajar. Los videos privados o borrados no se pueden marcar. Se
     leen hasta 200 videos; con todos marcados también se bajan los que
     siguen. La conversión con FFmpeg (códec y fotogramas) también funciona en
     listas: al terminar de bajar se convierte cada video, uno por uno; si uno
     falla se guarda su original y se sigue con los demás. Mientras baja, la descarga dice en qué video va ("Convirtiendo
     12/73"), y la barra y "Falta" son de la lista entera. En avanzado hay orden, fechas, tamaños, duración mínima,
     saltar directos, un máximo y pausas; se piden confirmar antes de bajar
     una lista entera. Cada video va a una carpeta con el nombre de la lista y
     sin emojis.
3. **Agregar a la cola** (Enter o Ctrl+Q) o **Descargar ahora** (Ctrl+D),
   que empieza aunque ya haya otras descargas en marcha. Bajan hasta 2 a la
   vez y se ven en la lista del inicio. La conversión por GPU se hace al
   terminar la descarga y el original se borra solo si salió bien.

## Teclas

Inicio, campo del enlace:

- Escribir o pegar (también Ctrl+V): ingresar el enlace
- ←→, Inicio/Fin y Ctrl+←→ (por palabra): mover el cursor; Supr y Retroceso borran
- Ctrl+Y: copiar el enlace · Ctrl+L (o Ctrl+U): limpiar la casilla
- Enter: analizar el enlace
- Tab o ↓: ir a la lista de descargas
- S (con el campo vacío): Ajustes
- Esc: salir (con descargas en curso pide confirmar)

Lista de descargas:

- ↑↓: moverse · Inicio/Fin: primera/última
- Espacio: ver los detalles
- Enter: abrir el archivo descargado (o ver el error)
- o: abrir la carpeta
- x o Supr: cancelar la descarga, o quitarla de la lista si ya terminó
- r: reintentar una descarga con error o cancelada
- c: quitar de la lista todas las terminadas
- s: Ajustes
- Tab o Esc: volver al campo del enlace

Ventana de detalles (Espacio en una descarga):

- Arriba el estado (Completado, Error, Descargando…), el título y el sitio.
- Botones (←→ o Tab para elegir, Enter o clic para pulsar): Abrir archivo,
  Mostrar en carpeta, Copiar enlace, Copiar detalles, Quitar de la lista y
  Borrar archivo (pide Enter otra vez). Con error o cancelada: Reintentar.
  En curso: Cancelar.
- Datos: formato, archivo, fotogramas (CFR o VFR), tamaño, enlace, cuándo se
  agregó y cuándo terminó, y el error completo si lo hubo.
- **Registro**: lo último que dijeron yt-dlp y FFmpeg, para ver si todo salió
  bien. ↑↓ y RePág/AvPág suben y bajan; Fin vuelve a lo último.
- Ctrl+Y copia todo (con el registro) · Esc cierra.

Opciones de descarga:

- ↑↓ o Tab: moverse · ←→: cambiar el valor o marcar
- Espacio: ver todas las opciones de la fila, marcar, editar un texto o
  elegir varios (idiomas de subtítulos, segmentos de SponsorBlock)
- Enter o Ctrl+Q: a la cola · Ctrl+D: descargar ahora · Esc: volver
- En las listas: ↑↓ mover, Enter elegir, Esc cerrar; en las de marcar,
  escribir busca y Espacio marca

Ajustes. Se guardan en `ajustes.json`, dentro de `~/.config/vget` (Linux),
`%APPDATA%\vget` (Windows) o `~/Library/Application Support/vget` (macOS), o en
la carpeta de `VGET_CONFIG_DIR`:

- **Descargas**: carpeta, nombre de archivo, tipo (video o solo audio) y
  calidad con que abre cada descarga; descargas a la vez (1 a 4) y fechar los
  archivos con la hora de descarga (`--no-mtime`).
- **Red**: reintentos, reintentos por parte, límite de velocidad, proxy,
  cookies del navegador o archivo de cookies, hacerse pasar por un navegador
  (`--impersonate`), región (`--xff`), versión de IP, tiempo de espera, pausa
  entre peticiones, descargar por partes, reintentos de página y conexiones
  con servidores antiguos. Se usan al analizar y al descargar.
- **Versión de vget**: al abrir, vget mira en GitHub si hay una nueva y pregunta
  "Sí / No" (←→ y Enter, S o N, o con el mouse). Con Sí baja el archivo de tu
  sistema, revisa su SHA-256, reemplaza el ejecutable y se vuelve a abrir; Esc
  cancela la descarga. En Linux y macOS el reemplazo es un `rename` atómico
  (con `sudo` si la carpeta es del sistema) y se abre con `exec` en la misma
  terminal. En Windows el `.exe` viejo se aparta (se borra en el próximo
  arranque), el nuevo toma su lugar y se abre en la misma consola. No pregunta
  con descargas en curso. Sin archivo para tu sistema, abre la página de la
  versión.
- **Motor de descarga**: versión y ruta de yt-dlp, FFmpeg/FFprobe y Deno,
  botones para buscar actualizaciones y abrir la carpeta, y programas propios
  (FFprobe se toma de la carpeta del FFmpeg propio).
- **Aceleración por GPU**: codificador, códecs, si puede leer con la GPU y
  los códecs que convierte el procesador.
- **Apariencia**: idioma (automático usa el del sistema; si vget no lo tiene,
  inglés) y mouse.
- ↑↓ mover · ←→ cambiar · Espacio abrir la lista, marcar o editar · Enter
  editar o pulsar · Ctrl+S guardar · Esc volver (con cambios sin guardar pide
  otro Esc). Debajo de la fila enfocada sale su explicación; un valor que no
  sirve se marca con ✕ y no deja guardar.

Con la lista de descargas vacía, el inicio muestra los consejos.

Mouse: clic para elegir (un segundo clic abre la lista o el archivo), rueda
para moverse; clic fuera de una lista la cierra. Se apaga en Ajustes, Apariencia
(con el mouse activo, Shift + arrastrar selecciona texto).

Ctrl+C sale desde cualquier pantalla.

Zoom: Ctrl + rueda, o Ctrl + y Ctrl - (Cmd en macOS). Lo hace la terminal. Si le
pasa Ctrl + rueda a vget, como Windows Terminal, vget suelta el mouse un segundo
y medio: el primer giro no hace nada y los siguientes ya hacen zoom.

## Para verlo como en el diseño

- Se adapta al tamaño: completa desde unas 80 x 30, minimalista en terminales pequeñas.
- Color de 24 bits (Windows Terminal, Kitty, WezTerm, Alacritty, etc.).
- En la consola clásica de Windows, cuya letra no trae todos los símbolos, se
  cambian solos por parecidos (`src/ui/glyphs.rs`). En los demás no cambia nada.
- En "Guardar en" basta el nombre (`Videos`, `Imágenes/Viaje`): cuelga de la
  carpeta personal y los nombres conocidos se le preguntan al sistema
  (`src/folders.rs`).

## Estructura

- `src/main.rs`: bucle principal y eventos
- `src/app.rs`: estado y teclado
- `src/ui/mod.rs`: inicio, animaciones y piezas comunes
- `src/ui/options.rs`: pantalla de opciones
- `src/ui/downloads.rs`: lista de descargas
- `src/ui/playlist.rs`: selector de videos de una lista
- `src/ui/settings.rs`: pantalla de Ajustes
- `src/settings.rs`: ajustes guardados, borrador y argumentos de red
- `src/theme.rs`: escala de grises
- `src/probe.rs`: analiza el enlace con el yt-dlp local
- `src/media.rs`: datos del video (resoluciones, pistas de audio, subtítulos)
- `src/photos.rs`: fotos de TikTok e Instagram, e historias de Facebook e Instagram
- `src/cookies.rs`: la sesión del navegador con rookie, en un cookies.txt temporal
- `src/update.rs`: aviso de versión nueva de vget y descarga desde GitHub
- `src/playlist.rs`: videos de una lista, lo marcado y `--playlist-items`
- `src/form.rs`: opciones de descarga y argumentos para yt-dlp
- `src/hw.rs`: detección de GPU (NVENC, AMF, VAAPI y VideoToolbox) con FFmpeg
- `src/queue.rs`: cola de descargas, progreso y conversiones (GPU y formato)
- `src/container.rs`: conversión propia a MOV, WebM y AVI
- `src/process.rs`: procesos en segundo plano y abrir archivos
- `src/text.rs`: casillas de texto con cursor
- `src/clipboard.rs`: copiar y pegar con el portapapeles del sistema
- `src/tools/mod.rs`: carpeta, versiones locales y revisión en segundo plano
- `src/tools/sources.rs`: dónde está la última versión en cada plataforma
- `src/tools/install.rs`: descarga, SHA-256 e instalación
- `assets/logo.txt`: logo
- `assets/vget.ico` y `build.rs`: icono del `.exe` de Windows
- `src/folders.rs`: carpetas del usuario según el sistema
- `src/i18n.rs`: idioma del sistema y traducciones
- `assets/i18n/*.json`: un archivo por idioma, con el texto en español como clave

## Idiomas

Para corregir una traducción, edita su archivo en `assets/i18n`. Los datos entre
llaves, como `{total}`, tienen que quedar igual. Los tests avisan si falta algún
texto o dato. Para probar un idioma sin cambiar los Ajustes:

    VGET_LANG=de vget
