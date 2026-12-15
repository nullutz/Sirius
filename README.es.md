# Sirius Workspace 2.6.1.22

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · **Español** · [العربية](README.ar.md)

[Documentación](docs/es/README.md) · [Arquitectura](docs/es/architecture/README.md) · [CLI y MCP](docs/es/cli-mcp.md)

Sirius Workspace organiza los iconos del escritorio de Windows 11 x64 en paneles. Guarda un diseño para cada espacio de trabajo y cambia de uno a otro con un atajo de teclado. Por ejemplo, puedes mostrar los archivos de un proyecto solo en el espacio de trabajo de la oficina y compartir un panel de herramientas en todos los espacios. Al agrupar, ordenar o fijar iconos, los archivos se quedan en su ubicación original.

> **Iconos del escritorio** · Al iniciarse por primera vez, Sirius intenta ocultar los iconos de Windows y mostrar los archivos y carpetas en paneles. Windows también oculta los iconos del sistema, como la Papelera de reciclaje. Pulsa **Ctrl + Alt + R** para mostrar u ocultar los iconos de Windows durante esta sesión. Para desactivar la gestión automática al iniciar Sirius, usa el menú del área de notificación.

## Primeros pasos

Descarga el instalador o el ZIP de la versión portátil desde [GitHub Releases](https://github.com/nullutz/Sirius/releases/latest). Sirius usa el idioma de Windows o el inglés si ese idioma no está disponible. Elige entre ocho idiomas en **Configuración → Preferencias y sistema → Idioma**.

1. Ejecuta el instalador o extrae todo el ZIP y abre `sirius-app.exe`. Mantén `sirius-shell.exe`, `sirius-cli.exe` y `sirius-mcp.exe` en la misma carpeta. Ambas versiones utilizan el mismo perfil de tu cuenta de Windows.
2. En cualquier panel, selecciona **… → Nuevo grupo**. Haz clic en el título para cambiarle el nombre. Arrastra los iconos hasta la línea de inserción o arrastra la barra de título para mover todo el panel.
3. Pulsa **Ctrl + Alt + W** para abrir el menú de espacios de trabajo. Crea uno a partir de una plantilla y pulsa **Ctrl + Alt + Flecha derecha** para pasar al siguiente.

Antes de actualizar, guarda una instantánea completa en **Configuración → Diseño y copias de seguridad → Exportar instantánea**. Espera la confirmación y sal de Sirius desde el área de notificación. El perfil se guarda en `%LOCALAPPDATA%\SiriusWorkspace`. Las instantáneas pueden contener rutas privadas y texto de las tarjetas. Evita publicarlas al informar de un problema.

## Guías por función

| Tarea | Guía |
| --- | --- |
| Instalar, actualizar o recuperar los iconos de Windows | [Primeros pasos](docs/es/guide.md) |
| Agrupar por extensión, cambiar el orden o fijar un icono | [Paneles, iconos y reglas](docs/es/features/panels.md) |
| Compartir un panel, gestionar tareas o buscar en varios espacios | [Espacios de trabajo y búsqueda](docs/es/features/workspaces.md) |
| Alinear paneles, ajustar los colores o recuperar un panel de otra pantalla | [Diseño y apariencia](docs/es/features/layout.md) |
| Deshacer cambios, guardar un diseño o restaurar un perfil | [Copias de seguridad y recuperación](docs/es/features/recovery.md) |
| Mover archivos en el disco o recibir un aviso para abrir un proyecto al cambiar de espacio | [Traslado de archivos y flujos de trabajo](docs/es/features/workflows.md) |

Pulsa **Ctrl + Alt + F** para buscar o **Ctrl + Alt + Espacio** para mostrar u ocultar los paneles. Si la aplicación no responde, selecciona **Restaurar los iconos del escritorio de Windows** en el menú Inicio o ejecuta `sirius-shell.exe --recover` desde la carpeta del programa.

## Ejecutar desde el código fuente

Necesitas Windows 11 x64, la cadena de herramientas MSVC de Rust, las herramientas de escritorio de C++ de Visual Studio y el SDK de Windows. Abre PowerShell en la raíz del repositorio y compila los cuatro ejecutables juntos.

```powershell
cargo build --locked --release -p sirius-app -p sirius-shell -p sirius-cli -p sirius-mcp
```

Al abrir `target\release\sirius-app.exe` se utiliza el perfil de tu cuenta de Windows. La versión de las herramientas de Rust se especifica en [rust-toolchain.toml](rust-toolchain.toml). Los enlaces relativos de la documentación apuntan al repositorio del código fuente.

## Licencia

Sirius Workspace se distribuye bajo la [licencia MIT](LICENSE).
