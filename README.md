# Blazon

[English](README.en.md) | **Español**

Personaliza el escritorio de Windows 11 entero con una sola app nativa y ligera: barra propia, notch, buscador, paneles, widgets, grupos de iconos y ventanas que se pegan entre sí. Sin cuentas, sin navegador por dentro y sin modificar archivos de Windows.

![Ajustes de Blazon, con el tema Vice](docs/screenshots/ajustes.png)

| Oscuro | Claro |
| --- | --- |
| ![Notch abierto con una nota](docs/screenshots/notch-oscuro.png) | ![Notch abierto con una nota](docs/screenshots/notch-claro.png) |
| ![Buscador](docs/screenshots/buscador-oscuro.png) | ![Buscador](docs/screenshots/buscador-claro.png) |
| ![Calendario y recursos](docs/screenshots/calendario-oscuro.png) | ![Calendario y recursos](docs/screenshots/calendario-claro.png) |

## Funciones

- **Barra** en lugar de la de Windows. Seis distribuciones (flotante, isla, dock, marco, mínima y clásica), en cualquier borde y en cada monitor. Al señalar una aplicación se ven sus ventanas en miniatura. Si prefieres otra cosa, se define módulo a módulo.
- **Notch**: hora, lo que suena y avisos pendientes por aplicación, aunque tengas Windows en No molestar. Al abrirlo hay controles multimedia, una repisa para dejar archivos a mano y una nota rápida.
- **Claude en el notch** (opcional). Ver [Claude](#claude).
- **Buscador**: aplicaciones, calculadora y órdenes propias. Se abre con `Alt+Mayús+Espacio` y, si quieres, con la tecla Windows. También sobre un juego a pantalla completa, con la barra y el notch a la vista.
- **Paneles** de volumen por aplicación, multimedia, calendario, Wi-Fi y Bluetooth, recursos y bandeja.
- **Temas**: Blazzito, Holograma, Vice, Synthwave, Minimal y Elegante, con editor y vista previa. Los colores pueden salir del fondo de pantalla. Se importan y exportan como un archivo que solo cambia el aspecto.
- **Widgets** de reloj, multimedia, calendario, sistema y notas, detrás de las ventanas.
- **Grupos de iconos** del escritorio, con buscador. Tus archivos no se mueven de carpeta.
- **Escritorios virtuales** con vista previa. Arrastra una ventana hasta el punto de un escritorio para llevarla.
- **Ventanas que se pegan**: cerca del borde de otra, se alinean con ella al soltarlas. Con **Mayúsculas**, sobre un lado de otra, se reparten su sitio; después, mover el borde común ajusta las dos.

La app está en español.

## Instalación

1. Descarga `Blazon_<versión>_x64-setup.exe` de la [última versión](https://github.com/blazzito/blazon/releases/latest).
2. Ábrelo. Es posible que SmartScreen avise de que no reconoce la app, porque el instalador no lleva un certificado de pago: **Más información > Ejecutar de todas formas**.

No pide permisos de administrador. Se instala en `%LOCALAPPDATA%\Programs\Blazon` y se desinstala desde la configuración de Windows; tus temas y ajustes se quedan en `%APPDATA%\Blazon`.

Requiere Windows 11 de 64 bits.

**Para volver a la barra de Windows:** clic derecho en la barra > **Salir de Blazon**. Si Blazon se cerrara de golpe, un segundo proceso la devuelve solo. En último caso, `blazon --restore`.

### Mayúsculas y FancyZones

FancyZones (PowerToys) usa también Mayúsculas al arrastrar y se queda con la tecla. Para repartir ventanas con Blazon, desactiva FancyZones o cambia esa opción suya. Pegar bordes funciona igual con los dos.

## Configuración

Casi todo está en clic derecho en la barra > **Ajustes**. Lo demás, en `%APPDATA%\Blazon\config.toml`, que viene comentado y se aplica al guardar.

## Claude

Necesita [Claude Code](https://claude.com/claude-code) instalado y con la sesión iniciada. Blazon no tiene cuenta ni clave propias: usa la tuya.

- **Preguntas rápidas**: se envían a Anthropic a través de tu Claude Code y gastan de tu plan. No pueden leer tus archivos ni ejecutar nada; solo buscar en internet. La conversación no se guarda.
- **Permisos**: si activas «Avisos de Claude Code aquí» en el menú del notch, las peticiones de Claude Code salen también ahí. Vale la primera respuesta, la des donde la des. Esa opción añade a Blazon en `~/.claude/settings.json`, con una copia previa al lado, y al quitarla lo deja como estaba.

## Privacidad

- No hay cuentas, anuncios ni estadísticas. Blazon no envía datos a ningún servidor propio.
- Al abrirse consulta en GitHub si hay una versión nueva; se puede apagar en Ajustes > Sistema. Nunca se instala sin que lo pidas, y solo si lleva la firma de Blazon.
- Para contar los avisos lee la base de notificaciones de Windows en este equipo: solo qué aplicación avisó y cuándo, no el contenido.
- Con la opción de la tecla Windows encendida, mira el teclado para saber si se pulsa sola. No guarda ni envía nada, pero algún juego con antitrampas puede recelar. Viene apagada.

## Consumo

Está hecho para no notarse: no sondea, duerme hasta que Windows avisa de algo y no se redibuja bajo un juego a pantalla completa. En el equipo de desarrollo, con dos monitores 3440×1440 y widgets, ocupa unos 45–65 MB de memoria privada.

## Compilar desde el código

Hace falta [Rust](https://rustup.rs/) estable con el toolchain MSVC y las Build Tools de Visual Studio (C++, con el SDK de Windows).

```powershell
cargo build --release
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1   # lo compila y lo instala
```

Comprobaciones:

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit            # cargo install cargo-audit
cargo deny check       # cargo install cargo-deny

.\scripts\check.ps1    # la barra de Windows vuelve si Blazon muere de golpe
.\scripts\measure.ps1  # memoria y CPU
```

## Publicar una versión (mantenedor)

1. Sube la versión en `Cargo.toml` (la de `[workspace.package]`, es la única) y compila para que pase a `Cargo.lock`.
2. Escribe las novedades en `CHANGELOG.md` y `CHANGELOG.en.md`, en una sección `## <versión>`.
3. Haz commit y push a `main`.
4. Ejecuta:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\release.ps1
   ```

El script compila el instalador, lo firma, genera `latest.json` y crea el release en GitHub. Con `-Local` hace todo menos publicar. La clave de firma vive fuera del repositorio (`%USERPROFILE%\.tauri\blazon.key`) y nunca entra en git.

## Créditos

[Norbanner](https://github.com/NobodyNot543/Norbanner) fue la inspiración. Blazon está escrito desde cero y no lleva código suyo.

## Licencia

MIT.
