# Paneles, iconos y reglas

[Inglés](../../features/panels.md) · [Chino simplificado](../../zh-CN/features/panels.md) · [Chino tradicional](../../zh-TW/features/panels.md) · [Japonés](../../ja/features/panels.md) · [Francés](../../fr/features/panels.md) · [Alemán](../../de/features/panels.md) · **Español** · [Árabe](../../ar/features/panels.md)

[Documentación](../README.md)

Usa un grupo para reunir elementos de distintas carpetas. Usa un panel de carpeta para seguir los cambios de un solo directorio. Ambos muestran referencias a tus archivos.

## Elegir un panel

| Objetivo | Cómo hacerlo |
| --- | --- |
| Reunir iconos en un solo lugar | Elige **… → Nuevo grupo**. Arrastra los iconos del escritorio al grupo o elige **Añadir referencia a un archivo** para incluir un archivo de otra carpeta. |
| Seguir una carpeta | Haz clic con el botón derecho en el icono de la bandeja del sistema y selecciona **Añadir panel de carpeta**. El panel muestra los elementos que contiene directamente esa carpeta. Usa **… → Cambiar carpeta vinculada** para elegir otra. |
| Seguir una lista de tareas | Crea una [tarjeta de tareas](workspaces.md#seguir-las-tareas). Solo los grupos integrados y personalizados permiten agrupar iconos al soltarlos sobre ellos. |

Haz clic en el título de un panel o pulsa **F2** para cambiarle el nombre. Pulsa **Intro** o **Tab** para guardar, o **Esc** para cancelar. Si cambias el nombre de un panel de carpeta, solo se modifica su título. Usa **Ocultar panel** para quitarlo de la vista. **Eliminar panel** también borra sus reglas y referencias. Eliminar un panel compartido afecta a todos los espacios de trabajo.

## Seleccionar y ordenar iconos

Usa **… → Vista de lista** o **Vista de cuadrícula** para cambiar cómo se muestran los archivos. Arrastra un rectángulo de selección o usa **Ctrl** y **Mayús** para seleccionar varios elementos. Haz clic en una zona vacía de un panel o del escritorio para borrar la selección. Usa las flechas para desplazarte y pulsa **Intro** o haz doble clic para abrir un elemento.

- **Asignar un grupo.** Arrastra los iconos a un grupo integrado o personalizado, o haz clic con el botón derecho y elige **Mover a grupo**. Las asignaciones manuales tienen prioridad sobre las reglas.
- **Elegir la posición.** Suelta los iconos en la línea de inserción. En la cuadrícula, apunta a la mitad izquierda o derecha de un icono. En la lista, apunta a la mitad superior o inferior de una fila. Si los sueltas en un espacio vacío, la selección se añade al final. Pulsa **Esc** o haz clic con el botón derecho para cancelar el arrastre.
- **Ordenar.** Al soltar iconos, el grupo de destino pasa a **Orden manual**. En **… → Ordenar**, elige nombre, fecha de modificación, tamaño de archivo o tipo. Al volver al orden manual se recupera la secuencia guardada. Los paneles de carpeta solo admiten ordenación automática.
- **Mantener un elemento arriba.** Haz clic con el botón derecho y elige **Fijar arriba**. Los elementos fijados se ordenan juntos por encima del resto. Elige **Desfijar** para devolver el elemento al orden normal dentro del mismo grupo.

Si reordenas un elemento clasificado automáticamente dentro de su grupo, seguirá sujeto a la clasificación automática. Para quitar una asignación manual, haz clic con el botón derecho en el elemento del escritorio y elige **Restaurar agrupación automática**.

## Clasificar archivos nuevos con reglas

Por ejemplo, crea un grupo llamado **Informes** y elige **… → Añadir regla de clasificación → Extensión**. Introduce `pdf,docx`. Los archivos nuevos del escritorio que coincidan aparecerán en Informes, salvo que tenga prioridad una regla anterior o una asignación manual.

| Regla | Ejemplo | Coincidencia |
| --- | --- | --- |
| Extensión | `pdf,docx` | Extensiones separadas por comas, sin distinguir mayúsculas de minúsculas |
| Prefijo | `Report-` | Inicio del nombre del archivo, sin distinguir mayúsculas de minúsculas |
| Expresión regular | `^Report-[0-9]{4}\.pdf$` | Nombre del archivo, distinguiendo mayúsculas de minúsculas de forma predeterminada |
| Carpeta de origen | Selecciona una carpeta del escritorio | Carpeta que contiene directamente el elemento |

Sirius comprueba primero las asignaciones manuales, aplica la primera regla que coincida, prueba las categorías integradas y, como último recurso, usa la Bandeja de entrada. Estas reglas se aplican a los elementos del escritorio. Un panel de carpeta siempre refleja el contenido del directorio vinculado.

Pulsa **Ctrl + Alt + W** y elige **Administrar reglas de clasificación** para reordenarlas, cambiar una condición o un destino, o eliminar una regla. **Organizar escritorio** en la bandeja del sistema restaura las categorías integradas que faltan y vuelve a examinar el escritorio conservando las asignaciones manuales.

## Buscar un elemento o reparar su referencia

- Escribe en un panel o pulsa **Ctrl + F** para filtrar por una parte del nombre del archivo. **Ctrl + A** selecciona todas las coincidencias. Pulsa **Esc** para quitar el filtro o **F5** para volver a examinar la carpeta.
- Las etiquetas de los archivos ocultan la última extensión. Por ejemplo, `Editor 6.4.lnk` aparece como `Editor 6.4`. Las carpetas y los archivos cuyo nombre empieza por un punto, como `.gitignore`, conservan sus nombres. Las búsquedas siguen teniendo en cuenta el nombre completo.
- Haz clic con el botón derecho en una referencia rota y elige **Localizar archivo** para buscar el original. Elige **Quitar referencia** para descartar una referencia externa o rota sin borrar el archivo.

## Acciones que afectan a los archivos

Haz clic con el botón derecho en un elemento y elige **Menú contextual de Windows** para acceder a los comandos nativos de archivos. Para operar sobre varios elementos, selecciona entre 2 y 128 elementos verificables de la misma carpeta y comprueba la cantidad en el menú. Los comandos de Windows y el arrastre a otras aplicaciones pueden mover, ejecutar o eliminar archivos. Deshacer cambios de diseño en Sirius no revierte esas acciones. Para trasladar archivos desde Sirius, usa la función independiente de [vista previa del traslado](workflows.md#mover-archivos-en-el-disco).
