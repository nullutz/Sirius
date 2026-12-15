# Copias de seguridad y recuperación

[Inglés](../../features/recovery.md) · [Chino simplificado](../../zh-CN/features/recovery.md) · [Chino tradicional](../../zh-TW/features/recovery.md) · [Japonés](../../ja/features/recovery.md) · [Francés](../../fr/features/recovery.md) · [Alemán](../../de/features/recovery.md) · **Español** · [Árabe](../../ar/features/recovery.md)

[Documentación](../README.md)

Elige el cambio más pequeño que resuelva el problema. Si solo necesitas recuperar los iconos del escritorio de Windows, [restaura su visibilidad](../guide.md#restaurar-los-iconos-del-escritorio-de-windows). Si se ha desconectado un monitor, [recupera sus paneles](layout.md#encontrar-un-panel-tras-cambiar-de-pantalla) antes de sustituir un diseño.

| Objetivo | Opción | Alcance |
| --- | --- | --- |
| Deshacer la última edición | **Ctrl + Z** o **Deshacer último cambio** | El cambio más reciente que se pueda deshacer, incluso en otro espacio de trabajo |
| Deshacer varios cambios de posición | **Diseño y copias de seguridad → Volver a un diseño anterior** | Posición, tamaño y visibilidad para la configuración de pantallas actual, con hasta cinco diseños anteriores |
| Conservar un diseño para recuperarlo más adelante | **Control y automatización → Diseños con nombre de este espacio de trabajo** | Hasta 16 diseños con nombre por espacio de trabajo |
| Copiar un espacio de trabajo | **Espacios de trabajo → Exportar espacio de trabajo actual** | Un archivo que puedes añadir como espacio de trabajo nuevo |
| Crear una copia antes de actualizar | **Diseño y copias de seguridad → Exportar instantánea** | Todos los espacios de trabajo, paneles, reglas, vínculos de monitores, diseños y preferencias de los espacios de trabajo |

**Ninguna de estas operaciones crea una copia de los archivos del escritorio ni revierte el traslado de archivos.** Guarda una copia independiente de tus archivos. Si una operación se detuvo a mitad del proceso, consulta [cómo recuperar un traslado interrumpido](workflows.md#recuperar-un-traslado-interrumpido).

## Restaurar un diseño

Para deshacer cambios recientes, pulsa **Ctrl + Z** dentro de un panel. Sirius suele conservar hasta 16 ediciones. En perfiles grandes puede conservar menos, sobre todo después de reiniciar. Para recuperar una distribución anterior sin cambiar el contenido de los paneles, desbloquea el diseño y elige **Configuración → Diseño y copias de seguridad → Volver a un diseño anterior**.

Si quieres reutilizar un diseño, abre **Control y automatización** desde la bandeja del sistema. En **Diseños con nombre de este espacio de trabajo**, elige **Guardar diseño actual** y dale un nombre, como `Presenting`. Puedes dejar desactivado el acceso externo.

Usa **Restaurar diseño** para recuperar la posición, el tamaño y la visibilidad de los paneles compatibles con las pantallas actuales. Los paneles bloqueados y los de pantallas desconectadas se quedan en su sitio. **Eliminar instantánea** quita únicamente el diseño con nombre seleccionado. Puedes deshacer la eliminación.

## Transferir un espacio de trabajo

1. En el espacio de trabajo de origen, pulsa **Ctrl + Alt + W** y elige **Exportar espacio de trabajo actual**. Elige una carpeta para `Workspace-<timestamp>.json`.
2. En el equipo de destino, elige **Importar como nuevo espacio de trabajo** en el mismo menú. Selecciona el archivo y elige un nombre único. Los espacios de trabajo existentes se conservan.
3. Comprueba las carpetas vinculadas y las referencias externas. La exportación incluye las rutas y omite los vínculos de uso compartido con otros espacios de trabajo. Si han cambiado las rutas, [vuelve a vincular los elementos que faltan](panels.md#buscar-un-elemento-o-reparar-su-referencia).

## Exportar una instantánea completa

1. Abre **Configuración → Diseño y copias de seguridad**.
2. Elige **Guardar instantánea** para usar la carpeta local `snapshots` o **Exportar instantánea** para elegir un destino para `Sirius-<timestamp>.json`.
3. Espera a que aparezca **Instantánea guardada** antes de salir. Solo puede ejecutarse una operación de instantáneas a la vez. El archivo refleja el estado al inicio de la exportación.

Para restaurarla, elige **Importar instantánea** y revisa la confirmación. **Una importación completa sustituye la colección actual de espacios de trabajo.** Importa solo archivos de confianza, ya que Sirius lee los directorios a los que hacen referencia. Puedes deshacer el cambio de diseño. Los vínculos de los flujos de trabajo de la sesión se borran y tendrás que volver a configurarlos. La importación completa mantiene la preferencia de control automático del escritorio.

Las instantáneas excluyen el historial de cambios que puedes deshacer, las credenciales de los clientes y los permisos de automatización. Los archivos del historial de sesiones y las plantillas de flujos de trabajo no se pueden importar como instantáneas de espacios de trabajo.

## Si falla el guardado o el inicio

Tu perfil se encuentra en `%LOCALAPPDATA%\SiriusWorkspace`.

| Ubicación | Contenido |
| --- | --- |
| `workspaces\default.json` | Sesión actual |
| `history\` | Sesiones anteriores guardadas para la recuperación automática |
| `snapshots\` | Instantáneas completas guardadas localmente |
| `recovery\` | Registros de recuperación y copias de datos dañados |
| `moves\` | Registros de traslados de archivos |
| `logs\` | Registros de diagnóstico |

Si falla el guardado, comprueba el espacio libre en disco y exporta una instantánea a otra ubicación con Sirius aún abierto. Al iniciarse, Sirius comprueba la sesión guardada y el historial. Si no puede cargar ninguno, elige una instantánea exportada de confianza cuando te lo pida. Mantén en privado los archivos del perfil, las instantáneas y los registros. Pueden revelar rutas, nombres de paneles o contenido de tarjetas.
