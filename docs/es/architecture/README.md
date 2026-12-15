# Arquitectura

[English](../../architecture/README.md) · [简体中文](../../zh-CN/architecture/README.md) · [繁體中文](../../zh-TW/architecture/README.md) · [日本語](../../ja/architecture/README.md) · [Français](../../fr/architecture/README.md) · [Deutsch](../../de/architecture/README.md) · **Español** · [العربية](../../ar/architecture/README.md)

[Documentación](../README.md)

El hilo de la interfaz Win32 de `sirius-app` gestiona el estado de los espacios de trabajo. Cada panel muestra una vista de ese estado y del índice actual de directorios. Al arrastrar un icono de un grupo a otro, cambian la asignación guardada y el orden de visualización. El traslado del archivo en disco, la visibilidad de los iconos del Explorador y el guardado de los espacios de trabajo tienen mecanismos de recuperación independientes.

```mermaid
flowchart TB
    C["Clientes CLI y MCP"] -->|Canalización con nombre| A["sirius-app"]
    I["Índice de directorios"] -->|Instantáneas de directorios| A
    A -->|Vistas de paneles| R["Motor de renderizado"]
    A -->|Inicia procesos auxiliares| H["sirius-shell"]
    A <-->|Carga y guardado| S["Almacenamiento del perfil"]
```

## Procesos y puntos de entrada

| Ejecutable | Función |
| --- | --- |
| [sirius-app.exe](../../../crates/sirius-app/src/main.rs) | Gestiona la sesión, las ventanas de los paneles y el bucle de mensajes. Procesa los comandos del área de notificación, los atajos de teclado, la configuración y las solicitudes de control. |
| [sirius-shell.exe](../../../crates/sirius-shell/src/lib.rs) | Aloja los controladores de imágenes y menús contextuales del Shell fuera del proceso de la interfaz. Otras instancias supervisan la aplicación o restauran los iconos del escritorio del Explorador. |
| [sirius-cli.exe](../../../crates/sirius-cli/src/main.rs) y [sirius-mcp.exe](../../../crates/sirius-mcp/src/main.rs) | Convierten las llamadas de la CLI o de MCP en solicitudes a la aplicación en ejecución. Ambos usan el catálogo de herramientas y el protocolo de canalizaciones con nombre de [sirius-ipc](../../../crates/sirius-ipc/src/lib.rs). |
| [sirius-setup.exe](../../../crates/sirius-setup/src/main.rs) | Instala los cuatro ejecutables para el usuario actual. [sirius-menu](../../../crates/sirius-menu/src/lib.rs) gestiona los comandos del fondo del escritorio y el registro para abrir la aplicación al iniciar sesión. El [menú moderno](../../../packaging/modern/README.es.md) también utiliza una DLL y un paquete MSIX. |

El [procedimiento de ventana](../../../crates/sirius-app/src/win.rs) pone los eventos de la aplicación en la cola del bucle de mensajes externo. Así evita que los bucles anidados de los cuadros de diálogo y las interacciones con el Shell obtengan dos referencias mutables simultáneas al estado de la aplicación. Los [hilos en segundo plano](../../../crates/sirius-app/src/jobs.rs) devuelven los resultados por un canal. Un hilo dedicado guarda las versiones del perfil de forma secuencial, mientras que las importaciones y exportaciones manuales se ejecutan de forma independiente.

## De una entrada de directorio a un grupo

1. [sirius-index](../../../crates/sirius-index/src/lib.rs) solicita a Windows las carpetas de escritorio personal y público, incluidas las ubicaciones redirigidas. Supervisa los directorios y lee sus elementos directos por lotes. La aplicación conserva la última lista completa hasta que llega el último lote y descarta los resultados de supervisiones o análisis de espacios de trabajo obsoletos.
2. [`classify`](../../../crates/sirius-app/src/model.rs) resuelve primero las asignaciones manuales. Para los demás elementos del escritorio, aplica las [reglas del usuario](../../../crates/sirius-index/src/rules.rs), después las categorías integradas y, por último, la bandeja de entrada. Un panel de carpeta muestra su directorio de forma independiente. La [búsqueda global](../../../crates/sirius-app/src/search.rs) también recopila títulos de paneles, texto de tarjetas y nombres de archivos de todos los espacios sin leer el contenido de los archivos.
3. La [lógica de ordenación](../../../crates/sirius-app/src/model/placement.rs) organiza las filas resultantes. `Workspace.pins` guarda las asignaciones manuales a grupos. `Panel.top` marca los elementos que se muestran primero y `Panel.order` registra el orden manual. Si fijas arriba un elemento clasificado automáticamente, su regla sigue vigente.
4. Al [soltar un elemento dentro de la aplicación](../../../crates/sirius-app/src/input/file_drag.rs), Sirius usa la posición del puntero al soltarlo para elegir el grupo y el punto de inserción. Antes de aplicar el cambio, [verifica el destino y los elementos](../../../crates/sirius-app/src/pins.rs). Si otra aplicación recibe el arrastre, la operación pasa por OLE de Windows y puede afectar a los archivos en disco.

Cuando están disponibles, el número de serie del volumen y el identificador de archivo permiten distinguir el archivo al que apunta una referencia de otro que lo haya sustituido en la misma ruta. Para seguir un cambio de nombre se necesita un índice completo y una coincidencia inequívoca. La existencia de varios enlaces físicos puede impedir esa identificación. Sin un identificador estable, Sirius comprueba la ruta y los metadatos guardados.

## Cómo se confirma un cambio

[`Session`](../../../crates/sirius-app/src/model.rs) contiene el documento actual de los espacios de trabajo, el historial de cambios que se pueden deshacer y los comprobantes de las solicitudes de control. El espacio activo ocupa los campos de primer nivel del documento. Los [demás espacios](../../../crates/sirius-app/src/spaces.rs) se guardan en `spaces.others`. Las preferencias de renderizado se aplican a todo el documento.

Un cambio reversible comienza con una copia del documento actual. `Session::commit` comprueba que la versión de partida siga vigente, propaga las definiciones y asignaciones de los paneles compartidos y valida el resultado antes de publicarlo. Las posiciones, la visibilidad y las reglas son propias de cada espacio. Si una asignación compartida entra en conflicto con una asignación privada de otro espacio, se rechaza todo el cambio.

La aplicación incrementa el número de revisión, pone en cola el guardado y actualiza las vistas afectadas. Al deshacer, restaura la versión anterior del documento para todos los espacios y conserva los identificadores ya asignados. Al marcar una tarea, actualiza las tareas correspondientes del historial para que el progreso se conserve al deshacer un cambio de diseño posterior. De forma similar, un traslado de archivo verificado actualiza las referencias en todo el historial.

## Pantallas, renderizado y entrada

[sirius-platform](../../../crates/sirius-platform/src/sampling.rs) relaciona las pantallas físicas con las áreas de trabajo de Windows. [sirius-core](../../../crates/sirius-core/src/display.rs) agrupa las pantallas duplicadas y construye una clave de diseño a partir de la identidad de las pantallas y de sus relaciones de duplicación. Reorganizar las mismas pantallas o cambiar sus frecuencias de actualización conserva la clave.

Un cambio en la configuración de pantallas cancela el arrastre en curso. [`TopologyGuard`](../../../crates/sirius-core/src/guard.rs) suspende el guardado de la geometría hasta recibir dos muestras coherentes. Si falla una consulta, las áreas de trabajo temporales permiten volver a poner las ventanas al alcance del usuario sin alterar el diseño guardado. La [proyección del diseño](../../../crates/sirius-core/src/layout.rs) usa los DPI, las áreas de trabajo y los anclajes a los bordes para situar los paneles y conserva su asociación con las pantallas desconectadas.

Cada perfil de pantallas conserva hasta cinco diseños anteriores. Una [instantánea de diseño con nombre](../../../crates/sirius-app/src/control/dispatch.rs) pertenece a un solo espacio de trabajo. Al restaurarla, se aplican la posición, el tamaño y la visibilidad a los paneles correspondientes que estén desbloqueados en las pantallas conectadas. Se conservan el contenido de los paneles y las asignaciones de archivos.

Cada panel tiene su propia ventana. [sirius-render](../../../crates/sirius-render/src/backend.rs) utiliza la misma pasada de dibujo de Direct2D para el renderizado por GPU y por software. La selección y la posición de desplazamiento se guardan fuera del motor de renderizado. Así, tras un reinicio del dispositivo, se pueden reconstruir los recursos gráficos sin reiniciar la vista. La [detección del elemento bajo el puntero](../../../crates/sirius-app/src/panel/submitted.rs) utiliza el último fotograma enviado a pantalla para evitar seleccionar otro archivo mientras un desplazamiento o una actualización del índice siguen pendientes de dibujarse.

## Control local

El [gestor de solicitudes de control](../../../crates/sirius-app/src/control.rs) comprueba los permisos en cada solicitud. El acceso está desactivado de forma predeterminada. Otros procesos de la misma sesión de Windows pueden usar los permisos concedidos. Los [botones de las tarjetas](../../../crates/sirius-render/src/widget.rs) hacen referencia a identificadores de acciones que la aplicación busca en el registro local de acciones autorizadas.

La [configuración del acceso local](../../../crates/sirius-app/src/control/access.rs) se guarda por separado de las instantáneas de los espacios de trabajo y del historial de cambios que se pueden deshacer. Incluye L0, los ajustes independientes de L1 a L3, las carpetas autorizadas y las acciones registradas en L4. Para reutilizar una autorización, la identidad de la carpeta o la huella digital del ejecutable deben coincidir con el registro original. Los tokens de acceso, los vínculos a eventos y las confirmaciones caducan al finalizar la sesión. Cada traslado y cada inicio requieren confirmación local.

Las solicitudes de escritura en los espacios de trabajo incluyen `expected_revision` y `operation_id`. La aplicación puede devolver un comprobante conservado para una solicitud idéntica y rechaza la reutilización del identificador para otra solicitud distinta. Las [operaciones con iconos](../../../crates/sirius-app/src/control/items.rs) también comprueban la generación del índice porque los archivos pueden cambiar entre dos modificaciones del espacio. La respuesta de escritura satisfactoria espera la confirmación del hilo de almacenamiento. El cliente puede agotar su tiempo de espera después de enviar la solicitud. Comprueba la revisión y el historial antes de reintentarla. Consulta [CLI y MCP](../cli-mcp.md).

## Persistencia y recuperación

El perfil se encuentra en `%LOCALAPPDATA%\SiriusWorkspace`. [sirius-storage](../../../crates/sirius-storage/src/lib.rs) mantiene un bloqueo exclusivo del perfil desde la recuperación del escritorio hasta el último guardado.

| Estado | Guardado y recuperación |
| --- | --- |
| Sesión · `workspaces/default.json` | El hilo de escritura conserva una versión anterior verificada en `history/`, fuerza la escritura en disco de un archivo temporal, lo comprueba y [lo renombra en el mismo directorio](../../../crates/sirius-storage/src/atomic.rs). Al iniciar, Sirius puede recuperar una versión verificada del historial e ignora los archivos temporales sin confirmar. Una interrupción puede hacer que se pierdan los cambios aún en cola en la memoria. |
| Exportaciones de espacios de trabajo | Una instantánea completa contiene todos los espacios y omite el historial para deshacer y los comprobantes de control. La exportación de un solo espacio excluye también los demás espacios y los vínculos de uso compartido. Las exportaciones pueden contener rutas locales. Una suma de comprobación detecta daños en los datos, pero no permite identificar al autor del archivo. |
| Visibilidad de los iconos del Explorador · `recovery/` | Antes de [gestionar los iconos del escritorio](../../../crates/sirius-app/src/takeover.rs), la aplicación comprueba que los paneles cubran los elementos del escritorio y que los controles de recuperación estén disponibles. Un [proceso supervisor y dos registros de recuperación](../../../crates/sirius-shell/src/desktop.rs) deben estar listos antes de ocultar los iconos. Al salir normalmente se restaura el estado anterior. Si la aplicación termina de forma inesperada, el programa auxiliar puede restaurarlo por su cuenta. |
| Traslados de archivos · `moves/` | [sirius-automation](../../../crates/sirius-automation/src/lib.rs) exige confirmación local y vuelve a verificar los directorios y archivos autorizados. En el mismo volumen, cambia el nombre del archivo. Entre volúmenes, lo copia y verifica el destino antes de eliminar el original. El registro de traslados usa la DPAPI de Windows del usuario actual. |

El traslado del archivo y el guardado del perfil se confirman por separado. Si Sirius se detiene entre ambos pasos, la [reparación de referencias](../../../crates/sirius-automation/src/repair.rs) comprueba los registros de traslados terminados, los permisos vigentes y las identidades de los archivos. Actualiza las referencias correspondientes sin repetir el traslado. Deshacer un cambio del espacio de trabajo no devuelve los archivos a su ubicación anterior.
