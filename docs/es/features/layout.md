# Diseño y apariencia

[English](../../features/layout.md) · [简体中文](../../zh-CN/features/layout.md) · [繁體中文](../../zh-TW/features/layout.md) · [日本語](../../ja/features/layout.md) · [Français](../../fr/features/layout.md) · [Deutsch](../../de/features/layout.md) · **Español** · [العربية](../../ar/features/layout.md)

[Documentación](../README.md)

Cada espacio de trabajo recuerda un diseño para cada combinación de pantallas. Organiza los paneles una vez con un monitor externo conectado y otra con la pantalla del portátil únicamente. Al volver a conectar el monitor, Sirius puede recuperar el diseño correspondiente.

## Organizar los paneles

| Objetivo | Acción |
| --- | --- |
| Mover y alinear | Arrastra la barra de título. Aparecerán guías cerca de los bordes de otros paneles visibles en la misma pantalla. Suelta el panel para alinearlo, aléjalo de la guía para ignorarla o pulsa **Esc** para cancelar. |
| Cambiar el tamaño o contraer | Arrastra la esquina inferior derecha. Haz clic en la zona vacía de la barra de título (o doble clic en el título) para contraer el panel o volver a expandirlo. |
| Mantener un panel en su sitio | Elige **… → Bloquear posición**. Usa **Bloquear diseño** en la bandeja del sistema para bloquear todo el diseño. |
| Evitar que se superpongan | Pulsa **Ctrl + Alt + W** y elige **Organizar paneles visibles en mosaico**. Sirius distribuye los paneles en cada pantalla y omite los bloqueados, los ocultos y los de pantallas desconectadas. Pulsa **Ctrl + Z** para deshacer toda la distribución. |
| Ocultar un panel | Elige **… → Ocultar panel**. Para volver a mostrarlo, abre **Visibilidad de los paneles** en la bandeja del sistema. |

Pulsa **Ctrl + Alt + Espacio** para ocultar temporalmente todos los paneles o volver a mostrarlos. Si prefieres usar el ratón, abre **Espacios de trabajo** y activa **Mostrar u ocultar paneles al hacer doble clic en una zona vacía del escritorio**. La opción dura toda la sesión actual. Si Sirius no puede determinar si la zona está vacía, ignora el doble clic.

## Encontrar un panel tras cambiar de pantalla

Sirius deja de guardar cambios de diseño mientras cambian las pantallas o la escala. Espera a que la configuración se estabilice antes de editarla.

1. Comprueba **Visibilidad de los paneles** en la bandeja del sistema. Si todos los paneles desaparecieron tras pulsar **Win + D**, usa el icono de la bandeja para recuperarlos.
2. Si has desconectado un monitor, elige **Recuperar paneles de pantallas desconectadas**. Los paneles volverán a estar a tu alcance temporalmente. Arrastra un panel recuperado para guardar una nueva posición en una pantalla disponible.
3. Si resulta difícil distinguir dos monitores del mismo modelo, [guarda una instantánea](recovery.md#exportar-una-instantánea-completa). Abre **Configuración → Diseño y copias de seguridad → Vincular monitor**, identifica la pantalla por sus coordenadas y elige **Crear un vínculo independiente**. Puedes quitar un vínculo manual desde el mismo menú.

## Personalizar un panel

Elige **… → Configuración → Apariencia del panel**. El panel actual aparece seleccionado. Puedes elegir otro, incluso si está oculto. Para usar ajustes predefinidos, abre **… → Apariencia**.

- Elige un tono en la barra y ajusta la saturación y el brillo en el área de color. También puedes introducir seis dígitos hexadecimales, como `4285F4`, y pulsar **Intro**. Usa las flechas para hacer ajustes precisos y **Re Pág** o **Av Pág** para cambiar el tono.
- Ajusta la opacidad (25–100 %), el tamaño de los iconos (16–96) o el radio de las esquinas (0–64). Los tamaños se adaptan a la escala de la pantalla. Arrastra para ver el resultado, suelta para guardar o pulsa **Esc** para cancelar.
- **Restaurar apariencia predeterminada** restablece los cuatro ajustes del panel seleccionado. Tras pedirte confirmación, **Aplicar a todos** los copia a todos los paneles del espacio de trabajo actual. Los paneles compartidos propagan el cambio a los demás espacios. Puedes deshacer la operación en un solo paso.

## Ajustar el renderizado

Abre **Configuración → Preferencias y sistema** para activar **Paneles oscuros** o usar la GPU mediante **Aceleración por hardware**. Si un panel pasa a usar el renderizado por software, elige **Reintentar renderizado** cuando el dispositivo se recupere.

**Vidrio esmerilado** está desactivado de forma predeterminada. Requiere aceleración por hardware, una opacidad inferior al 100 % para ver el fondo y compatibilidad de Windows con las transparencias. El renderizado por software suspende el efecto. **Ahorro de energía** vuelve opacos los paneles y suspende el efecto sin sobrescribir los valores de opacidad guardados.
