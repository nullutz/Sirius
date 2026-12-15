# Espacios de trabajo y búsqueda

[Inglés](../../features/workspaces.md) · [Chino simplificado](../../zh-CN/features/workspaces.md) · [Chino tradicional](../../zh-TW/features/workspaces.md) · [Japonés](../../ja/features/workspaces.md) · [Francés](../../fr/features/workspaces.md) · [Alemán](../../de/features/workspaces.md) · **Español** · [Árabe](../../ar/features/workspaces.md)

[Documentación](../README.md)

Un espacio de trabajo guarda paneles, reglas, asignaciones de iconos y un diseño para cada configuración de pantallas. Al cambiar de espacio de trabajo cambia la vista del escritorio. Los archivos siguen en su sitio.

## Crear un espacio de trabajo

Pulsa **Ctrl + Alt + W** para abrir **Espacios de trabajo**. Elige **Nuevo a partir de una plantilla**, selecciona una plantilla e introduce un nombre único. Sirius abre el nuevo espacio de inmediato. Usa **Ctrl + Alt + Flecha derecha** para recorrer los espacios o elige uno por su nombre en el menú.

| Plantilla | Punto de partida |
| --- | --- |
| Uso diario | Categorías integradas y Bandeja de entrada |
| Desarrollo | Añade grupos para archivos de código fuente como `.rs` y de configuración de proyectos como `.toml` |
| Investigación | Añade grupos para bibliografía, conjuntos de datos y manuscritos, incluidos archivos `.pdf`, `.csv` y `.tex` |
| Diseño | Separa los archivos fuente como `.psd` de los exportados como `.png` |
| Mínima | Empieza con la Bandeja de entrada y los paneles compartidos que haya |

Usa **Duplicar espacio de trabajo actual** para partir de los grupos, las reglas y el diseño que ya tienes. Cada perfil admite hasta 32 espacios de trabajo. Para eliminar uno, primero cambia a otro y elige **Eliminar espacio de trabajo**. Los archivos del disco se conservan. Si quieres llevar una copia independiente a otro equipo, [exporta un espacio de trabajo](recovery.md#transferir-un-espacio-de-trabajo).

## Compartir un panel

Para tener un panel de herramientas disponible en todos los espacios de trabajo, crea un grupo personalizado, añade tus accesos directos y elige **… → Compartir entre espacios de trabajo**. También puedes compartir paneles de carpeta y tarjetas.

| Se comparte entre espacios de trabajo | Se guarda por separado en cada espacio |
| --- | --- |
| Título, apariencia, contenido de las tarjetas y elementos asignados manualmente | Posición del panel, visibilidad y reglas de clasificación |

Un grupo compartido puede mostrar archivos distintos en cada espacio de trabajo según la clasificación automática. Si una asignación manual entra en conflicto con un grupo privado de otro espacio, resuelve el conflicto antes de compartir el panel.

Desactiva el uso compartido para conservar el panel en el espacio actual y quitar sus copias y las reglas relacionadas de los demás espacios. Elige **Eliminar panel** para borrar el panel compartido en todos los espacios. Puedes deshacer ambos cambios.

## Seguir las tareas

1. Pulsa **Ctrl + Alt + W**, elige **Nueva tarjeta de tareas** e introduce la primera tarea.
2. En la tarjeta, usa **… → Añadir tarea** para añadir otra.
3. Marca las tareas completadas para actualizar el progreso. Usa **Tab** o las flechas para desplazarte y **Espacio** o **Intro** para activar un control.

Marcar un elemento mantiene intacto el historial de cambios de diseño que puedes deshacer. Si deshaces la creación de la tarjeta, se elimina la tarjeta entera. Para que Sirius te pida confirmación al marcar el último elemento, [vincula una acción local](workflows.md#abrir-un-proyecto-cuando-se-produce-un-evento). Los clientes con permiso L1 también pueden [crear tarjetas](../cli-mcp.md#crear-una-tarjeta) con texto, indicadores de progreso, listas de tareas y botones de acción.

## Buscar en los espacios de trabajo

Pulsa **Ctrl + Alt + F**. La búsqueda abarca títulos de paneles, texto de tarjetas, tareas, referencias guardadas y el contenido directo de las carpetas del escritorio y las carpetas vinculadas. Busca en los nombres y el texto visible sin abrir los documentos.

Introduce varias palabras para exigir que aparezcan todas en el resultado. Por ejemplo, `report pdf` puede encontrar `Report-2026.pdf` aunque la extensión esté oculta. La lista muestra hasta 500 coincidencias. Añade otro término para acotar la búsqueda.

Selecciona un resultado y pulsa **Intro**. Si es un panel, una tarea o una referencia guardada, accederás a su panel y espacio de trabajo. Si es un archivo que Sirius encontró al examinar una carpeta, se abrirá su ubicación en el Explorador de archivos. Para buscar en un solo panel, usa el [filtro local](panels.md#buscar-un-elemento-o-reparar-su-referencia).
