# Traslado de archivos y flujos de trabajo

[Inglés](../../features/workflows.md) · [Chino simplificado](../../zh-CN/features/workflows.md) · [Chino tradicional](../../zh-TW/features/workflows.md) · [Japonés](../../ja/features/workflows.md) · [Francés](../../fr/features/workflows.md) · [Alemán](../../de/features/workflows.md) · **Español** · [Árabe](../../ar/features/workflows.md)

[Documentación](../README.md)

Abre **Control y automatización** desde la bandeja del sistema o desde Configuración. Puedes usar los comandos locales de esta página con el acceso mediante CLI y MCP desactivado. Los permisos de carpetas, las acciones registradas y los vínculos a eventos duran toda la sesión actual de Sirius.

## Mover archivos en el disco

**Al mover un icono a un grupo, el archivo se queda en su sitio. Al confirmar el traslado de un archivo, cambia su ruta en el disco.** Deshacer cambios de diseño o restaurar instantáneas de espacios de trabajo no devuelve los archivos a su ubicación anterior.

1. Elige **Carpetas para operaciones con archivos → Autorizar carpeta**. Concede acceso a las carpetas de origen y destino en unidades locales. Si la selección abarca varias carpetas de origen, autoriza cada una.
2. Selecciona entre 1 y 100 archivos normales en un panel. Haz clic con el botón derecho y elige **Vista previa del traslado de archivos**. Sirius debe poder verificar cada archivo. Se excluyen las carpetas, los enlaces, los marcadores de archivos sin copia local y las rutas de red.
3. Elige un destino autorizado. En caso de conflicto de nombres, puedes cancelar todo el lote, omitir los archivos con nombres repetidos o añadir un número a los nombres nuevos.
4. Revisa las rutas y los nombres en **Confirmar traslado de archivos**. Cancela para dejar los archivos intactos. Tras confirmar, comprueba cuántos archivos se han movido y cuántos se han omitido.

Sirius actualiza las referencias verificadas tras el traslado. Si [CLI o MCP](../cli-mcp.md#mover-archivos-o-iniciar-aplicaciones) tiene permiso L3, los clientes pueden solicitar vistas previas que revelan los nombres de los archivos. Cada traslado efectivo sigue requiriendo confirmación en este equipo.

## Recuperar un traslado interrumpido

Un lote puede detenerse después de haber movido algunos archivos. Comprueba ambas carpetas antes de iniciar otra operación.

- **Aún quedan archivos pendientes.** Vuelve a autorizar las carpetas correspondientes. Elige **Reanudar traslado interrumpido**, selecciona la operación y revísala antes de continuar.
- **El traslado terminó, pero una referencia apunta a la ruta anterior.** Autoriza la carpeta original, las intermedias y la final. Elige **Reparar referencias a archivos trasladados**. Sirius comprueba los registros de los traslados completados y la identidad de los archivos. Después actualiza las referencias coincidentes en el perfil y en el historial de cambios que puedes deshacer. Los archivos permanecen en su sitio.

Si se ha reutilizado una ruta anterior o hay varias coincidencias posibles, Sirius deja la referencia intacta. Tras comprobar la ubicación del archivo, usa **Localizar archivo** en el elemento con la referencia rota.

## Abrir un proyecto cuando se produce un evento

Por ejemplo, puedes hacer que Sirius te proponga abrir el editor cuando entres en un espacio de trabajo de desarrollo.

1. Cambia al espacio de trabajo de destino. En **Control y automatización → L4 Acciones autorizadas**, elige **Registrar lanzador de proyectos**. Asigna a la acción un identificador como `open_editor`, elige un archivo `.exe` local y selecciona la carpeta del proyecto. Sirius pasa esa carpeta como argumento. Usa **Registrar aplicación** para abrir una aplicación sin proyecto.
2. Revisa el ejecutable y la carpeta antes de conceder acceso. En **Al entrar en este espacio de trabajo**, selecciona la acción. Para activar una acción al terminar una lista de tareas, elige **Al completar la lista de tareas**.
3. Cuando vuelva a producirse el evento, Sirius esperará a que se guarde el cambio y te pedirá confirmación antes de iniciar la aplicación. Salir del espacio de trabajo, desmarcar una tarea completada o revocar la acción puede cancelar una solicitud pendiente.

Selecciona **Sin acción** en un evento para quitar el vínculo. Vuelve a registrar la aplicación si cambia su ejecutable. Los clientes con acceso pueden solicitar una acción registrada mediante su identificador. Solo el usuario local puede autorizar el inicio.

## Reutilizar la configuración de un flujo de trabajo

En **Plantillas de flujos de trabajo**, elige **Guardar flujo de trabajo actual como plantilla**. El archivo `Sirius-Workflow-<name>.json` contiene los vínculos a eventos y los identificadores de las acciones. Las rutas de las aplicaciones, las carpetas de los proyectos y los permisos permanecen en el equipo local.

Cambia al espacio de trabajo de destino y elige **Copiar de otro espacio de trabajo** o **Aplicar plantilla desde archivo**. Registra las acciones necesarias en el equipo local. Si un identificador no está disponible, elige una alternativa autorizada o deja el evento sin vincular. Al confirmar se sustituyen los dos vínculos de este espacio de trabajo y se cancelan sus solicitudes pendientes. Aplicar una plantilla no inicia ninguna aplicación.

Después de reiniciar, vuelve a registrar las acciones y aplica de nuevo la plantilla. **Borrar flujo de trabajo actual** elimina ambos vínculos y conserva las acciones registradas y las plantillas guardadas.
