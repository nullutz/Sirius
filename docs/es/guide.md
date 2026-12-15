# Primeros pasos

[English](../guide.md) · [简体中文](../zh-CN/guide.md) · [繁體中文](../zh-TW/guide.md) · [日本語](../ja/guide.md) · [Français](../fr/guide.md) · [Deutsch](../de/guide.md) · **Español** · [العربية](../ar/guide.md)

[Documentación](README.md)

Sirius funciona en Windows 11 x64. El botón **…** abre el menú del panel.

Sirius usa el idioma de Windows o el inglés si ese idioma no está disponible. Elige entre ocho idiomas en **Configuración → Preferencias y sistema → Idioma**.

## Elegir cómo ejecutar Sirius

| Versión | Cómo empezar |
| --- | --- |
| Instalador | Ejecuta el instalador. Instala Sirius para tu cuenta en `%LOCALAPPDATA%\Programs\Sirius Workspace` y añade accesos directos al menú Inicio para abrir la aplicación y restaurar el escritorio. En una instalación nueva también activa el menú contextual del escritorio. |
| Portátil | Extrae todo el ZIP en una carpeta permanente y abre `sirius-app.exe` desde ahí. Deja el programa auxiliar de Shell y los ejecutables de CLI y MCP junto a la aplicación. |
| Código fuente | Sigue las instrucciones de [Ejecutar desde el código fuente](../../README.es.md#ejecutar-desde-el-código-fuente) para compilar los cuatro programas. |

Las tres variantes utilizan los datos de `%LOCALAPPDATA%\SiriusWorkspace`. Al cambiar de versión se conserva la configuración. Cierra la copia en ejecución antes de iniciar otra.

## Primer inicio

Sirius examina las carpetas del escritorio personal y público, incluidas las que Windows haya redirigido. De forma predeterminada intenta gestionar los iconos del escritorio. Antes de ocultar los iconos de Windows, espera a que finalice el análisis, los paneles estén visibles y estén disponibles el icono del área de notificación, el atajo de recuperación y el programa auxiliar de recuperación. Los paneles muestran archivos y carpetas. Windows también oculta iconos del sistema, como la Papelera de reciclaje.

1. Haz clic con el botón derecho en el icono de Sirius del área de notificación y abre **Configuración → Preferencias y sistema**. Comprueba el estado de la gestión de los iconos. Desactiva **Gestión auto.** si quieres mantener los iconos de Windows junto a los paneles. **Gestionar ahora…** activa la gestión solo durante esta sesión.
2. Selecciona **… → Nuevo grupo**. Haz clic en el título, escribe un nombre y pulsa **Intro**. Arrastra un icono al grupo nuevo. El archivo se queda en su carpeta original.
3. Haz clic en el icono del área de notificación para mostrar u ocultar los paneles. Con el botón derecho puedes abrir la configuración, cambiar de espacio de trabajo o salir.

Si ves los iconos por duplicado, consulta el estado en **Preferencias y sistema**. Vuelve a mostrar los paneles ocultos que contengan elementos del escritorio y pulsa **F5** en un panel para repetir el análisis. Si otra aplicación utiliza el atajo de recuperación, Sirius conserva la visibilidad anterior de los iconos de Windows.

## Atajos globales

| Atajo | Función |
| --- | --- |
| **Ctrl + Alt + Espacio** | Ocultar o mostrar temporalmente todos los paneles. |
| **Ctrl + Alt + W** | Abrir el menú de espacios de trabajo. |
| **Ctrl + Alt + Flecha derecha** | Pasar al siguiente espacio de trabajo. |
| **Ctrl + Alt + F** | Buscar en todos los espacios de trabajo. |
| **Ctrl + Alt + R** | Mostrar u ocultar los iconos del escritorio de Windows sin cambiar la visibilidad de los paneles ni la configuración de inicio. |

Si un atajo no está disponible, usa el menú del área de notificación. En **Configuración → Preferencias y sistema**, activa **Abrir al iniciar sesión** para que Sirius se ejecute al entrar en Windows. **Menú contextual del escritorio** permite añadir o quitar los comandos de Sirius. En modo clásico, haz clic con el botón derecho en el fondo del escritorio y elige **Mostrar más opciones**.

## Restaurar los iconos del escritorio de Windows

Si Sirius ha ocultado los iconos de Windows, pulsa **Ctrl + Alt + R** para mostrarlos. Vuelve a pulsar el atajo para ocultarlos. Para ello, todos los elementos del escritorio deben estar accesibles en los paneles visibles y las herramientas de recuperación deben estar disponibles.

En el menú del área de notificación, elige **Restaurar los iconos de Windows y desactivar el control automático** para recuperar la visibilidad original. Los iconos que ya estaban ocultos seguirán ocultos. Al salir normalmente, Sirius restaura el estado anterior y conserva la preferencia de inicio.

Si la ventana principal o el icono del área de notificación no responden, elige **Restaurar los iconos del escritorio de Windows** en el menú Inicio o ejecuta este comando en PowerShell desde la carpeta del programa.

```powershell
.\sirius-shell.exe --recover
```

Si el Explorador se está reiniciando, espera a que se cargue el escritorio y vuelve a intentarlo. Si no se puede leer el registro de recuperación original, haz clic con el botón derecho en el escritorio y ajusta manualmente **Ver → Mostrar iconos del escritorio**.

## Actualizar o quitar Sirius

- **Actualizar.** [Exporta una instantánea completa](features/recovery.md#exportar-una-instantánea-completa) y espera la confirmación. Sal de Sirius desde el área de notificación y cierra los clientes conectados. Ejecuta el nuevo instalador o extrae el ZIP de la versión portátil en otra carpeta. Conserva la instantánea anterior a la actualización. Las versiones antiguas podrían rechazar un perfil guardado con una versión más reciente.
- **Instalación interrumpida.** Espera a que se cierre el instalador. Deja las copias de seguridad y `.sirius-setup-pending` en su lugar. Ejecuta de nuevo el mismo instalador para que recupere el estado anterior. Si detecta cambios en los archivos realizados por otro programa, conserva las copias de seguridad.
- **Versión instalada.** Sal de Sirius y desinstálalo en **Configuración → Aplicaciones → Aplicaciones instaladas** de Windows. Se conservan los archivos del escritorio, las preferencias, los diseños y las copias de seguridad.
- **Versión portátil.** Antes de salir, desactiva el menú del escritorio y el inicio automático al entrar en Windows. Restaura los iconos de Windows antes de eliminar la carpeta del programa.

A continuación, puedes [organizar iconos con reglas](features/panels.md) o [crear otro espacio de trabajo](features/workspaces.md).
