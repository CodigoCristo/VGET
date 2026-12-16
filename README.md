<div align="center">

<img src="logo_vget.png" alt="Logo de VGET" width="200">

**Descarga videos y música de cualquier sitio, desde una terminal bonita.**

Una interfaz para [yt-dlp](https://github.com/yt-dlp/yt-dlp),
hecha con Rust y [Ratatui](https://ratatui.rs).

[**Descargar**](https://github.com/CodigoCristo/VGET/releases/latest) ·
[Guía completa](docs/GUIA.md) ·
[Reportar un problema](https://github.com/CodigoCristo/VGET/issues)

</div>

---

## Funciones

- **Pega un enlace y listo.** YouTube, TikTok, Facebook, Instagram y los demás
  sitios que soporta yt-dlp.
- **No hay que instalar nada más.** VGET descarga yt-dlp, FFmpeg y Deno, verifica
  su SHA-256 y los mantiene al día.
- **Hasta 8K**, la calidad que elijas o los streams exactos de video y audio.
- **Listas y canales.** Un selector con búsqueda, orden y duración para marcar
  solo los videos que quieres.
- **Solo audio** en MP3, M4A, Opus, FLAC o WAV.
- **Historias de Facebook e Instagram:** con un enlace, todas las de esa persona,
  fotos y videos, en su mejor calidad y en su propia carpeta. Usa tu sesión del
  navegador.
- **Tu sesión, sola:** si un sitio pide iniciar sesión, vget la toma de tu
  navegador (Chrome, Firefox, Edge, Brave, Safari…) con
  [rookie](https://github.com/thewh1teagle/rookie), solo para ese sitio.
- **Se actualiza solo:** si hay una versión nueva pregunta al abrir y, con
  **Sí**, la baja, la verifica, la instala y se vuelve a abrir.
- **Fotos de TikTok e Instagram:** todas las de la publicación, en el mayor tamaño
  que da el sitio. En TikTok, también con su música.
- **Conversión a H.264, H.265 o AV1** con el procesador o con la GPU.
- **Fotogramas constantes** al convertir, de 23.976 a 120 fps, para editar en
  Premiere o DaVinci y compartir por WhatsApp.
- **Recorte:** baja solo el tramo que necesitas.
- **MP4, MKV, MOV, AVI o WebM**, y te dice antes de bajar si hará falta convertir.
- **Cola de descargas** con progreso, velocidad, tiempo restante y registro.
- **Subtítulos, capítulos, SponsorBlock**, portada, metadatos, proxy y cookies.
- **Teclado y mouse**, en cualquier terminal moderna.
- **En tu idioma:** español, inglés, portugués, francés y alemán. Se elige solo
  según tu sistema, o a mano en Ajustes.

### Conversión con la GPU

| Sistema | NVIDIA | AMD | Intel | Apple |
|---|---|---|---|---|
| Linux | NVENC | VAAPI | VAAPI | — |
| Windows | NVENC | AMF | — | — |
| macOS | — | — | — | VideoToolbox (H.264 y H.265) |

VGET prueba la GPU al abrir y solo ofrece lo que funciona en tu equipo. Si no hay
ninguna compatible, convierte con el procesador.

### Historias e inicio de sesión

Pega el enlace de una historia y VGET baja todas las de esa persona:

- **Facebook:** `facebook.com/stories/…`, fotos y videos hasta 1080p.
- **Instagram:** `instagram.com/stories/usuario/…` o una historia destacada
  (`/stories/highlights/…`), fotos y videos.

Las historias, los videos privados y los que tienen restricción de edad piden
iniciar sesión. En **Ajustes → Red → Cookies del navegador**, el modo
**Automático** (el de fábrica) busca tu sesión de ese sitio en tus navegadores
solo cuando hace falta. También puedes elegir un navegador fijo, o **Ninguno**.
VGET lee solo las cookies de ese sitio y se las pasa a yt-dlp en un archivo
temporal que borra al terminar.

| Sistema | Qué tener en cuenta |
|---|---|
| Linux | Funciona con Chrome, Chromium, Brave, Edge, Opera, Vivaldi y Firefox. |
| Windows | Cierra Chrome o Edge antes: mientras están abiertos bloquean sus cookies. Desde Chrome 130 hace falta abrir VGET como administrador; Firefox no tiene ese límite. |
| macOS | La primera vez, macOS pregunta si VGET puede usar la clave del navegador en el Llavero: elige **Permitir siempre**. Para Safari, la terminal necesita **Acceso total al disco**. |

Si acabas de iniciar sesión, cierra el navegador y vuelve a abrirlo para que
guarde la sesión.

### Versiones nuevas

Al abrir, VGET revisa si hay una versión nueva en GitHub y pregunta si quieres
actualizar. Con **Sí** baja el archivo de tu sistema, revisa su SHA-256, pone el
ejecutable nuevo en lugar del viejo y se vuelve a abrir solo. Si algo falla,
sigues con la versión que tenías.

- **Linux y macOS:** si VGET está en una carpeta del sistema, como
  `/usr/local/bin`, pide tu contraseña con `sudo` para instalarse.
- **Windows:** el `.exe` se reemplaza en su misma carpeta. Si está en una
  carpeta protegida, como Archivos de programa, muévelo a una tuya.

## Instalar

Baja el archivo de tu sistema desde
[**Releases**](https://github.com/CodigoCristo/VGET/releases/latest):

| Sistema | Archivo |
|---|---|
| Windows 10 y 11 (Intel o AMD) | `vget-windows-x64.exe` |
| Windows en ARM | `vget-windows-arm64.exe` |
| macOS (Apple Silicon e Intel) | `vget-macos-universal.tar.gz` |
| Linux x64 | `vget-linux-x64.tar.gz` |
| Linux ARM64 | `vget-linux-arm64.tar.gz` |

La primera vez necesita internet para bajar sus herramientas.

### Windows

Abre el `.exe` con doble clic. Como no está firmado, puede salir "Windows
protegió su PC": elige **Más información → Ejecutar de todas formas**. Se ve
mejor en [Windows Terminal](https://aka.ms/terminal).

### macOS

```bash
tar -xzf vget-macos-universal.tar.gz
xattr -d com.apple.quarantine vget
./vget
```

El segundo comando hace falta porque el programa no está firmado por Apple. Si
responde que no existe ese atributo, sigue con el siguiente.

### Linux

```bash
tar -xzf vget-linux-x64.tar.gz
sudo install -Dm755 vget /usr/local/bin/vget
vget
```

Necesita glibc 2.35 o superior (Ubuntu 22.04, Debian 12, Fedora 36, Arch…).

### Comprobar la descarga

Cada versión incluye `SHA256SUMS.txt`:

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
```

## Uso rápido

1. Pega un enlace y presiona **Enter**.
2. Elige calidad, formato y carpeta. **Espacio** muestra las opciones de cada fila.
3. **Enter** lo agrega a la cola; **Ctrl+D** lo baja ya.

| Tecla | Qué hace |
|---|---|
| `↑` `↓` | Moverse |
| `←` `→` | Cambiar una opción |
| `Espacio` | Ver las opciones o los detalles de una descarga |
| `Tab` | Ir a la lista de descargas |
| `S` | Ajustes |
| `Esc` | Volver o salir |

Todo lo demás está en la [guía completa](docs/GUIA.md).

## Compilar

Necesitas [Rust](https://rustup.rs) 1.88 o superior y un compilador de C.

```bash
git clone https://github.com/CodigoCristo/VGET.git
cd VGET
```

### En Linux

Instala el compilador de C: `sudo pacman -S base-devel` en Arch o
`sudo apt install build-essential` en Debian y Ubuntu.

```bash
cargo build --release
```

Queda en `target/release/vget`.

### En macOS

```bash
xcode-select --install
cargo build --release
```

Queda en `target/release/vget`. No se puede compilar desde Linux ni Windows,
porque hace falta el SDK de Apple.

### En Windows

Instala las [Build Tools de Visual Studio](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
con "Desarrollo para el escritorio con C++".

```powershell
cargo build --release
```

Queda en `target\release\vget.exe`.

### Para Windows, desde Linux

Instala MinGW: `sudo pacman -S mingw-w64-gcc` en Arch o
`sudo apt install mingw-w64` en Debian y Ubuntu.

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

Queda en `target/x86_64-pc-windows-gnu/release/vget.exe`.

## Publicar una versión

GitHub Actions compila para los tres sistemas y crea el release al subir una
etiqueta. Cambia `version` en `Cargo.toml`, compila una vez para actualizar
`Cargo.lock`, haz commit y luego:

```bash
git tag v0.2.0
git push origin main v0.2.0
```

## Uso responsable

Descarga solo contenido propio, libre o que tengas permiso de guardar, y respeta
las condiciones de cada sitio. VGET es un proyecto independiente, sin relación
con yt-dlp ni con los sitios que soporta.

## Gracias a

[yt-dlp](https://github.com/yt-dlp/yt-dlp) ·
[FFmpeg](https://ffmpeg.org) ·
[Deno](https://deno.com) ·
[Ratatui](https://ratatui.rs)

## Licencia

[MIT](LICENSE): puedes usar, modificar y compartir VGET, conservando el aviso de
autoría. yt-dlp, FFmpeg y Deno se descargan aparte y tienen sus propias licencias.
`vendor/rookie` es una copia de rookie (MIT) con los cambios de `vendor/rookie/VGET.md`.
