# Menú contextual del escritorio de Windows 11

[Inglés](README.md) · [Chino simplificado](README.zh-CN.md) · [Chino tradicional](README.zh-TW.md) · [Japonés](README.ja.md) · [Francés](README.fr.md) · [Alemán](README.de.md) · **Español** · [Árabe](README.ar.md)

[Documentación](../../docs/es/README.md)

Haz clic con el botón derecho en una zona vacía del escritorio de Windows para abrir **Sirius Workspace**. El menú clásico aparece en **Mostrar más opciones**. Para activar o desactivar el menú, abre **Configuración → Preferencias y sistema → Menú contextual del escritorio**. La integración solo registra `DesktopBackground` y deja intactos los menús de archivos, carpetas, fondos de carpeta y unidades.

## Componentes y registro

El menú moderno requiere Windows 11 x64, compilación 26100 o posterior. El [instalador](../../crates/sirius-setup/build.rs) acepta los dos componentes opcionales juntos o los omite ambos. Se encuentran en la misma carpeta que `sirius-app.exe`.

| Componente | Función |
| --- | --- |
| [`SiriusMenu.dll`](menu.cpp) | Implementa el submenú `IExplorerCommand` en un proceso sustituto de COM de Windows. |
| [`SiriusIdentity.msix`](AppxManifest.xml) | Declara la identidad del paquete, la clase COM y el comando del escritorio. Windows localiza el ejecutable y la DLL a partir de la ubicación externa registrada. |

El [manifiesto del paquete](AppxManifest.xml) y el [manifiesto de la aplicación](../../crates/sirius-app/app.manifest) deben coincidir en el nombre del paquete (`SiriusWorkspace.Desktop`), el identificador de la aplicación (`SiriusWorkspace`) y el editor (`CN=Sirius Workspace`).

El [instalador](../../crates/sirius-setup/src/system.rs) activa el menú en una instalación nueva, lo mantiene desactivado durante una actualización si así lo habías configurado y respeta los registros de otras copias. [`sirius-menu`](../../crates/sirius-menu/src/lib.rs) usa el menú clásico por usuario cuando faltan ambos componentes. Si Windows rechaza el registro moderno, Sirius solo vuelve al menú clásico tras verificar que se ha eliminado el registro fallido.

## Identificadores de comandos

Al abrir el submenú moderno se lee `HKCU\Software\SiriusWorkspace\MenuState` sin iniciar Sirius. Los bits 0, 1 y 2 indican, respectivamente, si los paneles están ocultos temporalmente, si el diseño está bloqueado y si hay cambios que se puedan deshacer. Al elegir una acción, el menú ejecuta el archivo `sirius-app.exe` de la misma carpeta con `--command N`. Los [identificadores de los comandos del escritorio](../../crates/sirius-menu/src/action.rs) se mantienen aunque cambie el orden del menú.

| ID | Acción |
| --- | --- |
| 1 | Mostrar u ocultar todos los paneles |
| 2 | Bloquear o desbloquear el diseño |
| 3 | Crear un grupo |
| 4 | Añadir un panel de carpeta |
| 5 | Organizar el escritorio |
| 6 | Deshacer el último cambio, opción desactivada en el menú moderno si el historial está vacío |
| 8 | Abrir el selector de espacios de trabajo |
| 7 | Abrir la configuración |

Para los identificadores 1 y 2, el menú moderno también pasa `--observed 0` o `--observed 1`. Si otra acción ya ha cambiado el estado correspondiente desde que abriste el menú, Sirius omite el comando. El menú clásico envía únicamente el identificador e invierte el estado actual.
