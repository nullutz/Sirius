# CLI y MCP

[English](../cli-mcp.md) · [简体中文](../zh-CN/cli-mcp.md) · [繁體中文](../zh-TW/cli-mcp.md) · [日本語](../ja/cli-mcp.md) · [Français](../fr/cli-mcp.md) · [Deutsch](../de/cli-mcp.md) · **Español** · [العربية](../ar/cli-mcp.md)

[Documentación](README.md)

Usa `sirius-cli.exe` para ejecutar comandos desde scripts o `sirius-mcp.exe` para conectar un cliente del protocolo de contexto de modelo (MCP). Ambos ofrecen las mismas herramientas. La aplicación Sirius en ejecución comprueba los permisos, aplica los cambios y pide confirmación antes de mover archivos o iniciar aplicaciones.

## Activar el acceso local

Abre `sirius-app.exe`. En Configuración, activa **CLI / MCP** y confirma la solicitud. También puedes abrir **Control y automatización** desde el área de notificación y activar L0.

**Otros programas de tu sesión de Windows pueden utilizar los permisos que concedas.** El acceso local está desactivado de forma predeterminada. En **Control y automatización**, elige L1, L2 y L3 por separado. Al activar uno de estos permisos, los demás quedan como estaban.

Sirius guarda en este equipo la configuración de L0, las opciones de L1 a L3, las carpetas autorizadas y las acciones registradas en L4. Los permisos que revoques de forma individual seguirán revocados al reiniciar. Si actualizas desde una versión que solo guardaba L0, solo se conserva ese ajuste. Cada sesión utiliza un token de acceso nuevo.

| Nivel | Acciones que puede realizar el cliente |
| --- | --- |
| L0 | Leer la disposición de pantallas y paneles, los nombres de espacios e instantáneas, el contenido de las tarjetas, el historial y los identificadores de acciones registradas. Los nombres de los iconos requieren L2. |
| L1 | Crear y actualizar tarjetas. |
| L2 | Leer nombres de iconos, cambiar grupos y orden, editar paneles, gestionar espacios de trabajo e instantáneas del diseño, enviar lotes de comandos y deshacer cambios de diseño. Para editar el contenido de las tarjetas sigue siendo necesario L1. |
| L3 | Ver una vista previa y solicitar el traslado de archivos entre carpetas autorizadas. Las vistas previas pueden revelar nombres de archivos. Cada traslado requiere confirmación local. |
| L4 | Solicitar por identificador el inicio de una aplicación o un lanzador de proyectos registrado en el equipo. Cada inicio requiere confirmación local. |

Espera a que terminen las operaciones en curso. Si desactivas L0 o eliges **Desactivar el acceso y revocar todos los permisos**, Sirius borra todos los permisos guardados, las autorizaciones de carpetas y las acciones registradas. También invalida el token actual y elimina los vínculos de los flujos de trabajo.

## Usar la CLI

Abre PowerShell en la carpeta que contiene `sirius-app.exe`. Los dos primeros comandos funcionan sin conexión a Sirius. Los demás necesitan L0.

```powershell
.\sirius-cli.exe tools
.\sirius-cli.exe schema move_desktop_items
.\sirius-cli.exe get_topology_and_layout
.\sirius-cli.exe list_workspaces
.\sirius-cli.exe read sirius://panels
'{"preview":true}' | .\sirius-cli.exe organize_desktop_items -
```

La sintaxis es `sirius-cli.exe [call] <tool> [JSON | -]`. Omite el argumento para enviar un objeto vacío o usa `-` para leer un objeto JSON en UTF-8 desde la entrada estándar. El código de salida `0` indica éxito, `1` que la aplicación rechazó la solicitud y `2` un error de argumentos o de comunicación.

Usa `read` con `sirius://monitors`, `sirius://workspaces`, `sirius://panels` o `sirius://history`. Para consultar los detalles de un panel, incluidos los componentes de una tarjeta, sustituye el número de `sirius://panels/7` por un `panel_id` actual.

## Conectar un cliente MCP

Selecciona **Control y automatización → Ver ruta del ejecutable MCP stdio**. Copia la ruta absoluta y úsala en el cliente como comando de inicio del servidor. En esta configuración TOML, sustituye la ruta de ejemplo por la de tu equipo.

```toml
[mcp_servers.sirius]
command = 'C:\Tools\Sirius Workspace\sirius-mcp.exe'
```

El transporte predeterminado es stdio. `sirius-cli.exe --stdio` ofrece la misma interfaz. El cliente puede ver las herramientas disponibles antes de que se inicie la aplicación. En cada llamada a una herramienta o lectura de un recurso, la CLI y el servidor stdio buscan la instancia de Sirius que se ejecuta desde la misma carpeta de instalación. Si se define `SIRIUS_TOKEN`, solo usan ese token. Para recuperar la detección automática, elimina la variable del entorno del cliente y reinícialo.

### Acceso HTTP local opcional

Obtén el token en **Control y automatización → Ver token de sesión (HTTP / modo de compatibilidad)**. Pásalo al proceso del servidor mediante `SIRIUS_TOKEN` y ejecuta `.\sirius-mcp.exe --http 8765`. Configura el cliente para enviar solicitudes POST a `http://127.0.0.1:8765/mcp` con estas cabeceras.

```http
Origin: http://127.0.0.1:8765
Authorization: Bearer <session-token>
Content-Type: application/json
Accept: application/json, text/event-stream
```

En MCP `2026-07-28`, el cliente también debe incluir `MCP-Protocol-Version` y `MCP-Method` con valores que coincidan con el cuerpo de la solicitud. Las llamadas a herramientas y las lecturas de recursos requieren además `MCP-Name`. Si el token cambia, reinicia el servidor HTTP con el nuevo token y actualiza las credenciales del cliente. Evita guardar el token en scripts o en el repositorio.

## Enviar un cambio

1. Llama a `get_topology_and_layout`. Si la operación tiene éxito, la respuesta incluye `ok: true`, el campo `revision` en el nivel superior y un objeto `data` con `workspace_id`, `panels` y `snapshots`. En MCP, la respuesta de la herramienta se encuentra en `structuredContent`.
2. Revisa el destino y consulta la vista previa si está disponible. Usa la `revision` actual como `expected_revision` y genera un `operation_id` único para cada escritura.
3. Si la revisión está desactualizada, vuelve a leer el diseño y revisa los cambios. Si una solicitud se interrumpe, comprueba `sirius://history` y el resultado real antes de repetirla. Reutiliza el identificador y los argumentos solo al repetir la misma solicitud sin cambios.

Este ejemplo de L2 crea un grupo virtual en el espacio de trabajo activo. Comprueba qué espacio está seleccionado antes de ejecutarlo.

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Projects"
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Compress | .\sirius-cli.exe create_panel -
```

| Tarea | Herramientas y argumentos |
| --- | --- |
| Gestionar espacios de trabajo | `create_workspace` acepta `name` y, opcionalmente, `template` (`default`, `coding`, `research`, `design` o `clean`) o `copy_current: true`. Usa `switch_workspace` con `workspace_id`. |
| Editar grupos | `create_panel` requiere `title`. Usa `panel_id` con `update_panel` o `delete_panel`. Al eliminar el panel se conservan los archivos. |
| Guardar o restaurar un diseño | `snapshot_layout` y `restore_layout` reciben `name`. Cada espacio admite hasta 16 diseños con nombre. `delete_layout_snapshot` requiere el nombre exacto y `workspace_id`. |
| Actualizar una tarjeta | `upsert_widget_content` recibe `title` y `components`. Incluye `panel_id` para reemplazar el contenido de una tarjeta. Consulta los tipos de componentes y sus campos con `schema upsert_widget_content`. |
| Combinar cambios | `batch` acepta entre 1 y 64 entradas en `commands`, cada una con el formato `{"tool":"create_panel","arguments":{"title":"Inbox 2"}}`. Incluye los metadatos de escritura solo en el nivel superior. Cada comando requiere sus propios permisos. |
| Deshacer | `undo_last_transaction` revierte el último cambio de diseño que se pueda deshacer. No devuelve los archivos a su ubicación anterior ni revierte el inicio de una aplicación. |

Los cambios de un lote se aplican juntos. Envía aparte las consultas y ediciones individuales de iconos, las solicitudes para deshacer, los traslados de archivos y el inicio de aplicaciones. No se admite anidar llamadas a `batch`. Sirius rechaza escrituras que dejen el diseño sin cambios.

## Crear una tarjeta

Este ejemplo crea una lista de lectura en el espacio activo. Con L0 el cliente puede leer el texto. Activa L1 para crear o actualizar la tarjeta.

```powershell
$layout = .\sirius-cli.exe get_topology_and_layout | ConvertFrom-Json
if (-not $layout.ok) { throw "Cannot read the current layout" }
@{
    title = "Reading list"
    components = @(
        @{ type = "Header"; text = "This week" }
        @{ type = "Checklist"; items = @(
            @{ id = "notes"; text = "Review notes"; checked = $false }
        ) }
    )
    expected_revision = $layout.revision
    operation_id = [guid]::NewGuid().ToString()
} | ConvertTo-Json -Depth 8 -Compress | .\sirius-cli.exe upsert_widget_content -
```

Para sustituir el contenido, incluye el `panel_id` devuelto, la lista completa de componentes, la revisión actual y un nuevo identificador de operación. Cada tarjeta admite entre 1 y 64 componentes y hasta 128 tareas con identificadores únicos. También puedes usar `Text`, `KeyValue`, `ProgressBar` (0–1), `Divider`, `Status` y `ActionButton`. Los botones requieren el [identificador de una acción registrada en el equipo](features/workflows.md#abrir-un-proyecto-cuando-se-produce-un-evento).

## Organizar iconos por nombre

**Estas herramientas cambian la agrupación y el orden de los iconos. Los archivos permanecen en su ubicación original.** También necesitas L2 para buscar iconos o consultar la vista previa de cada elemento. Las herramientas actúan sobre los grupos integrados y virtuales del espacio activo. Quedan excluidos los paneles de carpeta y las tarjetas.

```powershell
.\sirius-cli.exe list_desktop_items
'{"query":"Editor","kind":"shortcut"}' | .\sirius-cli.exe search_desktop_items -
```

Busca un nombre sin rutas ni comodines. `contains` (opción predeterminada), `prefix` y `suffix` no distinguen mayúsculas de minúsculas. Con `match` igual a `exact`, se respeta el uso de mayúsculas y minúsculas en el nombre completo o el alias del acceso directo sin `.lnk` o `.url`. Puedes filtrar por `panel_id` o un `panel_title` único, además de `kind`, `assigned` (grupo manual) y `pinned` (fijado arriba). Usa `data.next_offset` como el siguiente `offset` hasta recibir null. El valor predeterminado de `limit` es 50 y el máximo es 200.

Para previsualizar el cambio de grupo de un acceso directo, pasa este objeto a `move_desktop_items`. Sustituye el identificador del espacio, el nombre, el identificador del elemento y el destino por los valores de tu consulta.

```json
{
  "workspace_id": 3,
  "preview": true,
  "items": [
    {
      "name": "Editor.lnk",
      "item_id": "8b2c5f0a1d6e9347b4a9c308ef27d6150fb2a51ec073964f125acd79683eb402",
      "target_panel_title": "Projects",
      "position": 0
    }
  ]
}
```

| Herramienta | Efecto |
| --- | --- |
| `move_desktop_items` | Asigna el elemento a `target_panel_id` o a un `target_panel_title` único. Omite `position` para añadirlo al final. |
| `reorder_desktop_items` | Reordena elementos en el grupo actual. Cada elemento necesita `position`. |
| `pin_desktop_items` | Fija un elemento en la parte superior sin cambiar su grupo. |
| `unpin_desktop_items` | Quita la fijación y conserva el grupo. |
| `reset_desktop_items` | Elimina la asignación manual. Los elementos del escritorio vuelven a la clasificación automática. Los elementos externos pierden su referencia. |

Cada llamada acepta entre 1 y 100 elementos. Proporciona el `name` exacto e incluye el `item_id` devuelto para distinguir nombres repetidos. Repite la consulta si vuelves a conectarte. Las posiciones empiezan en cero. Sirius retira primero la selección e inserta los elementos en el orden solicitado, dentro de la sección de elementos fijados o de la sección normal. Usa posiciones consecutivas para mantener juntos varios elementos.

Revisa en la vista previa los grupos compartidos que puedan afectar a otros espacios. Para aplicar los cambios, pon `preview` en `false` en la solicitud original y añade `expected_revision` y un nuevo `operation_id`. Si un elemento falta, se repite o es ambiguo, se rechaza toda la solicitud.

Para agrupar mediante reglas, `organize_desktop_items` con solo `{"preview":true}` devuelve recuentos globales con L0. Añadir `groups` o aplicar cambios requiere L2.

## Mover archivos o iniciar aplicaciones

**`confirm_move` cambia la ubicación de los archivos en el disco.** Primero [autoriza carpetas o registra un lanzador en el equipo](features/workflows.md). Usa `list_actions` para obtener los identificadores de las acciones y, con L3 activado, los `root_ids` autorizados.

1. Llama a `preview_move` con entre 1 y 100 archivos normales. Por ejemplo, sustituye los identificadores y el nombre en `{"files":[{"root_id":1,"name":"notes.txt"}],"destination_id":2,"conflict":"abort"}`. Si hay un conflicto de nombres, la opción predeterminada `abort` cancela la operación. Usa `skip` para omitir duplicados o `rename` para añadir un número.
2. Revisa los nombres propuestos. En un plazo de cinco minutos, pasa `data.id` como `preview_id` a `confirm_move` junto con los metadatos de escritura. Comprueba los detalles en Sirius y confirma en el equipo.

Para iniciar una acción registrada, llama a `run_action` con `action_id` y los metadatos de escritura. Cada solicitud requiere confirmación local. Si se interrumpe la conexión, comprueba si la aplicación se inició antes de repetir la solicitud.
