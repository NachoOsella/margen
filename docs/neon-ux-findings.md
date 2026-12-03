# Hallazgos de las auditorías Neon High de Margen

Segunda ronda de revisión en Antigravity sobre `21b485a`, después de integrar la primera ronda de UX. Este archivo reúne los dos informes completos. Los enlaces al código y las mediciones corresponden a esa revisión, no a los cambios de implementación posteriores.

- [Escritorio nativo](#escritorio-nativo): escala, selección, Markdown y Theme Studio en `apps/margen` y `core-config`.
- [Lector web](#lector-web): lectura en teléfono, búsqueda, navegación y apariencia en `apps/margen-web-next`, publicado en GitHub Pages.

Cada informe distingue los defectos observados, las hipótesis pendientes de prueba y los hallazgos de código. Las paletas, los tamaños y el backlog son propuestas de Neon, no decisiones adoptadas ni resultados de la implementación. Las referencias privadas de Obsidian no se incluyen. Los nombres de capturas de evidencia corresponden a escenas sintéticas y se conservan para identificar las comprobaciones.

## Escritorio nativo

> **Base auditada:** checkout principal en `HEAD` `21b485a` (working tree limpio; integra las mejoras previas de ambos Opus, min-layout `900×600` y Theme Studio).
> **Método (read-only):** inspección de código (`apps/margen`, `crates/core-config`, `crates/core-markdown`, `crates/core-editor`, Rune pinned `3592b1e33c4ffd62162c47ad71128a3109956df9`), contraste visual contra las 5 referencias locales autorizadas (sin transcribir texto de notas ni usar el vault del usuario), 26 capturas headless en bóvedas sintéticas aisladas bajo un directorio temporal (`1500×844`, `1200×750` y `900×600`, EN/ES, Reading/Live/Theme Studio/Picker/Split/Tabs/Palette) y verificación matemática de contraste WCAG 2.1 en espacio lineal (idéntico al compositing de Rune).

---

### 1. Revalidación de cambios integrados y regresiones

| Área verificada | Estado tras integración (`21b485a`) | Evidencia / Nota |
|---|---|---|
| **Theme Studio a `900×600` y `1200×750`** | **Mejora validada en estado estable (`--frames 4`), regresión en frame 0** | A partir del frame 2 (`on_layout`), Studio colapsa limpiamente a 1 columna en `900×600` y muestra 2 columnas sin truncar en `1200×750`. **Sin embargo**, en el primer frame (`--snap` por defecto sin `--frames`), `State::open_with` inicia con `window_width: 1500.0` ([main.rs:399](../apps/margen/src/main.rs#L399)), pintando 1 frame roto en 2 columnas (`"Body..."`, `"Seco..."`, `"Delete theme"` cortado) antes de reacomodar. |
| **Split panes + Properties a `900×600`** | **Mejora validada en estado estable (`--frames 4`)** | Con `pane_floor` ([theme.rs:636](../apps/margen/src/theme.rs#L636)), `property_key_width` ([theme.rs:674](../apps/margen/src/theme.rs#L674)) y `statusbar::view_counts_fitted` ([statusbar.rs:88](../apps/margen/src/statusbar.rs#L88)), el split a `900×600` ya no pisa paneles ni desborda la barra de estado (se reduce a `7 backlinks`). Mismo salto visual de 1 frame si `pane.width == 0.0`. |
| **Color Picker a `900×600` y `1500×844`** | **Validado** | Cabe íntegro a `900×600` (`max_w(580.0)`, `w_frac(0.94)`), con contraste AA vivo y foco por teclado. |
| **Settings ES a `900×600`** | **Validado con observación menor** | `Ajustes → General` en español no recorta el control segmentado (`Código fuente \| Vista en vivo \| Vista de lectura`), aunque la etiqueta izquierda (`Vista de pestañas nuevas`) envuelve en 3 líneas. |
| **Muchas pestañas (`tabs-many`) a `900×600`** | **Regresión observada** | Al hacer scroll horizontal al último tab activo (`2026-08-10`), el borde derecho y el botón `×` de cierre de la pestaña activa quedan recortados por el clip del `tab-list` ([workspace.rs:215-228](../apps/margen/src/workspace.rs#L215-L228)). |
| **Paridad Live Preview vs Reading** | **Regresiones/brechas activas** | Ver §4: `==highlight==` funciona en Live pero sale crudo en Reading; título de callout va coloreado en Live pero monocromático en Reading; citas/callouts en Live tienen sangría fantasma en la 1.ª línea; los colores hardcoded de callouts fallan AA en tema claro. |

**Cómo revalidar regresiones:** ejecutar capturas headless **siempre con `--frames 4`** (para permitir settle de `on_layout` y `scroll_into_view`) en `1500×844` y `900×600` sobre una bóveda sintética en un directorio temporal (nunca contra `fixtures/sample-vault` en modo escritura), más pruebas unitarias de contraste WCAG y de escalado proporcional en `apps/margen/src/theme.rs` y `crates/core-config/src/theme.rs`.

---

### 2. Diagnóstico de escala («se siente todo muy chiquito»)

Comparando las capturas de Margen (`1500×844` y `900×600`) con las referencias de Obsidian (1-3), la sensación de «todo muy chiquito» no viene de un solo valor, sino de **cinco factores acumulados más un defecto estructural de no-escalado**:

#### 2.1 Causas medidas en el estado actual

| Causa | Valor actual en código | Por qué se siente pequeño o estrecho | Propuesta Desktop (default) |
|---|---|---|---|
| **Cuerpo de nota (`editor.font_size`)** | `16.0` px ([settings.rs:144](../crates/core-config/src/settings.rs#L144)) | En `1500×844` con 224 px de vacío lateral por lado, `16 px` luce ligero y pequeño frente a la lectura de referencia (~17.5-18 px efectivos). | **`17.0` px** (o `17.5` px; mantener slider `12-32 px`) |
| **Interlineado (`editor.line_height`)** | `1.5` (`24 px`) ([settings.rs:145](../crates/core-config/src/settings.rs#L145)) | Adecuado para `16 px`, pero ajustado para párrafos largos, listas y bloques con chips/código inline. | **`1.6`** (`~27 px` en `17 px`) |
| **Ancho máximo (`editor.line_width`)** | `700.0` px ([settings.rs:146](../crates/core-config/src/settings.rs#L146)) | En `1500×844`, el viewport útil mide `1148 px`: `700 px` deja ~39% de vacío lateral y aprieta tablas de 3-4 columnas y propiedades. | **`760.0` px** (con `px(32.0)` en viewport amplio y `px(20.0)` si `pane.width < 560`) |
| **Escala de encabezados y título** | **Hardcoded (no escala con `note_size`)**: `inline_title = 26`, `h1 = 26`, `h2 = 22`, `h3 = 18`, `h4 = 16`, `h5 = 14`, `h6 = 13` ([theme.rs:755-793](../apps/margen/src/theme.rs#L755-L793), [editor_view.rs:1462-1471](../apps/margen/src/editor_view.rs#L1462-L1471)) | 1) `inline_title == h1 == 26 px` (sin jerarquía entre título de archivo y H1, y apenas 1.62× el cuerpo frente a ~2.0× en referencia). 2) `h5 (14)` y `h6 (13)` son **más chicos que el cuerpo (16)**. 3) **Bug probado en captura `23_specimen_scale20_1500.png`:** al subir `editor.font_size` a `20 px`, **H3 (`18`) y H4 (`16`) quedan más chicos que el párrafo normal (`20`)**. | **Escala relativa a `note_size`** (`em` redondeado a `0.5 px`):<br>• `note_title`: `1.85×` (`31.5 px` / lh `1.22`)<br>• `h1`: `1.70×` (`29 px` / lh `1.25`)<br>• `h2`: `1.42×` (`24 px` / lh `1.30`)<br>• `h3`: `1.22×` (`21 px` / lh `1.35`)<br>• `h4`: `1.08×` (`18.5 px` / lh `1.40`)<br>• `h5`: `1.00×` (`17 px` / lh `1.45`, semibold + muted/color)<br>• `h6`: `0.94×` (`16 px` / lh `1.45`, semibold + tracking `0.3`) |
| **Tablas (`table_text`) y código (`code_font_size`)** | `TABLE_SIZE = 13.0` / `lh 18.0` ([theme.rs:757-758](../apps/margen/src/theme.rs#L757-L758)); `code_font_size = 13.0` ([settings.rs:434](../crates/core-config/src/settings.rs#L434)); `#tag` en Reading hardcoded `11.5 px` ([reading.rs:1556](../apps/margen/src/reading.rs#L1556)) | Las tablas a `13 px` dentro de una nota de `16-20 px` se ven diminutas (ver `01_gruvbox_reading_1500.png` vs ref 1 y 3). El código inline a `13 px` (`0.81×` del cuerpo, o `0.65×` cuando el usuario sube el cuerpo a `20 px`) y los tags a `11.5 px` rompen el ritmo de línea. | • `table_text`: **`(note_size * 0.92).clamp(13.5, 28.0)`** (`~15.5 px` / lh `1.45`, celdas `px(12) py(9)`).<br>• `code_font_size` default: **`14.5` px** (y en inline code: `code_size.max((note_size * 0.88).round())` o factor relativo si no hay override explícito).<br>• `#tag` inline: **`(note_size * 0.85).round()`** (`14.5 px` en `17 px`), con padding vertical visible. |
| **Chrome UI (`ui_font_size` y alturas fijas)** | `ui_font_size = 13.0` ([settings.rs:433](../crates/core-config/src/settings.rs#L433)), `UI_SMALL_SIZE = 11.0`, `status = 12.0`, `TREE_ROW_HEIGHT = 24.0`, `STATUS_HEIGHT = 24.0`, `CONTROL_HEIGHT = 30.0`, `TAB_STRIP_HEIGHT = 40.0` ([theme.rs:649-754](../apps/margen/src/theme.rs#L649-L754)) | En `1500×844`, el árbol de archivos (`24 px`), pestañas y barra de estado (`24 px`) se perciben apretados. Además, cuando el usuario sube `ui_font_size` a `15-20 px` (probado en `23_specimen_scale20_1500.png`), `TREE_ROW_HEIGHT` (`24`) y `STATUS_HEIGHT` (`24`) **no crecen**, apretando el texto contra los bordes. | • `ui_font_size` default: **`14.0` px** (con `UI_LINE = 20.0`, `UI_SMALL_SIZE = 12.0`).<br>• Derivar alturas de fila desde `theme.ui(400.0).line_height`: `tree_row_height = (ui_lh + 8.0).max(28.0)`, `status_height = (status_lh + 10.0).max(26.0)`, `menu_row_height = (ui_lh + 10.0).max(30.0)`. |
| **Checklists y marcadores de lista** | Reading: `task_marker` fijo `15×15` ([reading.rs:851](../apps/margen/src/reading.rs#L851)), `BULLET_DOT` fijo `5.0` ([reading.rs:842](../apps/margen/src/reading.rs#L842)). Live: `side = (note_size * 0.86).round()` ([editor_view.rs:1979](../apps/margen/src/editor_view.rs#L1979)). | En Reading no escalan con `note_size`; a `17-20 px` los checkboxes quedan chicos frente a la ref 2 (donde cada checkbox ocupa casi la altura de las mayúsculas). | Unificar ambos modos: checkbox `side = (note_size * 0.92).clamp(14.0, 24.0).round()` (`16 px` en `17 px`), `bullet_dot = (note_size * 0.32).clamp(5.0, 8.0).round()`, `list.gap(6.0)`. |
| **Hover preview de enlace** | `PREVIEW_WIDTH = 400.0`, `PREVIEW_MAX_HEIGHT = 420.0`, título en `theme.ui(600.0)` ([wikilinks.rs:17-19, 439](../apps/margen/src/wikilinks.rs#L17-L19)) | Aceptable en `1500×844` (ver `14_wikilinks_preview_1500.png`), pero con notas a `17 px` el cuerpo dentro del card queda más estrecho que en ref 3 y sin acotar al ancho del viewport en `900×600`. | `PREVIEW_WIDTH = (state.window_width - 32.0).min(460.0)` y `PREVIEW_MAX_HEIGHT = (state.window_height * 0.62).clamp(240.0, 480.0)`, preservando jerarquía de título/callout del destino. |

#### 2.2 Criterios para que el aumento de escala NO rompa nada

1. **Zoom y escalado futuro sin colisiones:** ningún tamaño tipográfico dentro de una nota (título, H1-H6, tabla, código inline, tag, footnote, checkbox, viñeta) ni ninguna altura de fila/control en chrome (`tree_row`, `status_bar`, `menu_row`, `tab_strip`, `property_field`) puede usar constantes absolutas desconectadas de `note_size` o `ui_size`.
2. **Tablas en pane estrecho (`900×600` y splits):** mantener `min_w(0.0)` y `.wrap()` en celdas ([table.rs:72](../apps/margen/src/table.rs#L72)); en panes `< 480 px`, reducir padding horizontal de celda de `12 px` a `8 px` y permitir `table_text` con `clamp` mínimo `13 px` para evitar columnas de 1 letra.
3. **Splits (`900×600`):** conservar `PANE_USABLE_WIDTH = 220.0`, `property_key_width(pane_width)` y `HEADER_COMPACT_WIDTH = 520.0`; en `statusbar::view_counts_fitted`, escalar los umbrales `FULL_MIN_ROOM / PROPERTIES_MIN_ROOM / WORDS_MIN_ROOM` por `theme.ui_size / 13.0` para que el texto más grande nunca desborde el pane derecho.
4. **Modales (`Settings`, `Palette`, `Picker`, `Vault Switcher`):** en `900×600`, `PALETTE_WIDTH` debe ser `(state.window_width - 32.0).min(700.0)` (hoy fijo `700.0`), `PALETTE_TOP` relativo (`(state.window_height * 0.10).clamp(32.0, 100.0)`), y `SETTINGS_NAV_COMPACT_WIDTH` / filas de Studio mantener `min_w(0.0)` + `truncate()` + `scroll` vertical.
5. **Teclado y virtualización:** `virtual_rows` en `sidebar.rs:298-303` recibe una altura fija por fila (`theme::TREE_ROW_HEIGHT`); al derivarla de `theme.ui_size`, pasar `theme.tree_row_height()` de forma consistente al cálculo de filas virtuales y al contenedor de `entry_row` para no desincronizar `Up/Down` ni `scroll_into_view`.

---

### 3. Auditoría de rayas/barras decorativas (#4, #5 y todos los duplicados del patrón)

El usuario pidió quitar o sustituir **#4** (raya amarilla horizontal arriba de la pestaña activa) y **#5** (raya amarilla vertical a la izquierda del archivo seleccionado), sin perder semántica de selección, foco visible, marcas útiles de Markdown ni indicadores de estado.

#### 3.1 Inventario completo en `apps/margen/src`

| # | Ubicación exacta | Patrón actual | Veredicto | Sustitución recomendada (sin perder semántica) |
|---|---|---|---|---|
| **1 (#4)** | [workspace.rs:339-352](../apps/margen/src/workspace.rs#L339-L352) | Barra superior de `2 px` (`theme.accent.alpha(0.85)`) sobre la pestaña activa. | **QUITAR** | La pestaña activa ya fusiona su superficie (`tab_active == bg_primary`) con el cuerpo de la nota, tiene borde `[1, 1, 0, 1]` y texto `500` en `text_normal`. Para distinguir **pane activo vs pane inactivo** en split: atenuar el texto de la pestaña activa en panes inactivos (`text_muted` en vez de `text_normal`) y mantener `tab_active` ligeramente más cercano a `bg_secondary` en panes inactivos: igual que Obsidian ref 1-3, cero rayas. |
| **2 (#5)** | [sidebar.rs:597-606](../apps/margen/src/sidebar.rs#L597-L606) | Barra vertical izquierda de `2 px` (`style.accent`) en la fila seleccionada del explorador. | **QUITAR** | Conservar el pill redondeado `item_active` (con contraste sutil sobre `bg_secondary`), texto `500` en `text_normal`, `Current::Page`, `focus_selected(true)` y el anillo de foco neutro (`focus_ring_color`). Igual que Obsidian ref 1-3 (en ref 2 el archivo activo además toma tono semántico suave opcional o solo pill `item_active` limpio). |
| **3** | [ribbon.rs:55-64](../apps/margen/src/ribbon.rs#L55-L64) | Barra vertical izquierda de `2×16 px` (`theme.accent`) en el botón activo del ribbon. | **QUITAR** | Duplica señal: `icon_toggle` ([widgets.rs:143-179](../apps/margen/src/widgets.rs#L143-L179)) **ya** pinta `accent_soft` + ícono en `theme.accent` cuando `active == true`. Quitar la rayita lateral limpia el borde izquierdo de la ventana. |
| **4** | [palette.rs:414-423](../apps/margen/src/palette.rs#L414-L423) | Barra vertical izquierda de `3 px` (`theme.accent`) en la fila seleccionada de Command Palette / Quick Switcher (ver `18_palette_900.png`). | **QUITAR** | La fila ya tiene pill `item_active` + `focus_selected(true)` + match resaltado. Eliminarla unifica la selección de listas con `vault_switcher.rs`, `rightpanel.rs` (Tags) y `controls::dropdown_menu`. |
| **5** | [graph/view.rs:660-663](../apps/margen/src/graph/view.rs#L660-L663) | Subrayado inferior de `1 px` (`theme.accent`) dentro del botón activo de profundidad local. | **QUITAR** | El botón ya tiene pill `item_active` + peso `600` (`text_normal`), exactamente igual que los controles segmentados. |
| **6** | [study/view.rs:621](../apps/margen/src/study/view.rs#L621) | Guión decorativo `18×2 px` (`theme.accent`) delante de la etiqueta `ANSWER` en `reveal_rule`. | **QUITAR / SIMPLIFICAR** | Usar una línea hairline continua (`theme.border`) a ambos lados del eyebrow `ANSWER` (sin guión de acento). |
| **7** | [tab_menu.rs:112-121](../apps/margen/src/tab_menu.rs#L112-L121) | Punto `6×6 px` en `theme.accent` junto a la pestaña activa en el menú desplegable de pestañas. | **REEMPLAZAR POR CHECK** | Sustituir el punto de acento por `icon(&icons::CHECK, 14.0).color(theme.accent)` (consistente con `controls::dropdown_menu` en [controls.rs:229-233](../apps/margen/src/settings/controls.rs#L229-L233)) manteniendo `item_active`. |

#### 3.2 Elementos que **SÍ deben conservarse** (semántica útil, no decoración)

- **Rail de cita (`blockquote`) y callout** ([reading.rs:631](../apps/margen/src/reading.rs#L631), [editor_view.rs:1604-1622](../apps/margen/src/editor_view.rs#L1604-L1622), [study/rich.rs:263-286](../apps/margen/src/study/rich.rs#L263-L286)): convención Markdown esencial.
- **Anillo de foco por teclado** ([theme.rs:282-284](../apps/margen/src/theme.rs#L282-L284)): neutro `text_muted.alpha(0.8)` (≥ 3:1 en todas las superficies, testeado).
- **Indicador de estado de sincronización** ([statusbar.rs:203](../apps/margen/src/statusbar.rs#L203)) y **punto de aviso/error** ([workspace.rs:106-110](../apps/margen/src/workspace.rs#L106-L110)): comunican estado del sistema.
- **Barra de progreso de sesión de estudio** ([study/view.rs:534-539](../apps/margen/src/study/view.rs#L534-L539)) y **borde izquierdo de advertencia de examen** ([study/view.rs:2694](../apps/margen/src/study/view.rs#L2694)): datos y alerta real.
- **Borde de selección de tarjeta de tema activo** en Gallery ([settings/palette.rs:224-249](../apps/margen/src/settings/palette.rs#L224-L249)) y **checkboxes/toggles/sliders**: estado interactivo estándar.

*(Nota sobre tests: revisar y actualizar el test existente [tests.rs:3354](../apps/margen/src/tests.rs#L3354) que actualmente aserta `assert_eq!(rule.fill, rt.state.theme(true).accent)` sobre la barra que se retira).*

---

### 4. Auditoría de estilos Markdown reales (estado actual vs límites de formato/plataforma)

| Elemento Markdown | `core-markdown` (Reading AST) | `core-editor` (Live `Syntax`) | Render hoy en Desktop (`reading.rs` / `editor_view.rs`) | Configurable hoy en `Theme`? | Límites / Notas |
|---|---|---|---|---|---|
| **Título de nota** (nombre archivo) | N/A (derivado de path) | N/A (fuera del `TextEdit`) | `26 px` fijo, `text_normal` monocromático ([reading.rs:199](../apps/margen/src/reading.rs#L199)) | No (solo `text_normal`) | Sin escala relativa a `note_size` ni token propio (`md_title`). |
| **Encabezados H1-H6** | Sí (`Heading { level: 1..=6 }`) | Sí (`Syntax::Heading(1..=6)`) | Tamaños fijos `26/22/18/16/14/13`, **todos `text_normal`** sin color semántico ([reading.rs:526](../apps/margen/src/reading.rs#L526), [editor_view.rs:1645](../apps/margen/src/editor_view.rs#L1645)) | No | Peso máximo Inter bundled en Rune es `600` (SemiBold); aceptable, aunque con fuentes de sistema puede usar `700`. |
| **Viñetas / Listas numeradas** | Sí (`List { ordered, start }`) | Sí (`Syntax::ListMarker`) | Reading: dot fijo `5 px` + número `text_muted`. Live: `list_marks::bullet` en `text_muted` | No | `BULLET_DOT` no escala en Reading; falta token `md_list_marker`. |
| **Tareas / Checklists (`- [ ]`, `- [x]`)** | Sí (`TaskState`) | Sí (`Syntax::Task { checked }`) | Reading: checkbox `15×15` fijo, `disabled(true)` (no interactivo en Reading), relleno `theme.accent` (amarillo en Gruvbox). Live: `list_marks::image` interactivo, relleno `theme.accent`. Texto tachado/atenuado opcional al completar: **no existe**. | No (atado a `accent`) | En `reading.rs` el checkbox es `disabled(true)`; en Live funciona el click sin perder cursor. Separar `md_check` (o heredar de `accent`) permite que el check sea verde sin teñir todo de verde. |
| **Negrita (`**...**`)** | Sí (`Inline::Strong`) | Sí (`Syntax::Bold`) | Solo `weight(600.0)` sobre `text_normal` ([reading.rs:1504](../apps/margen/src/reading.rs#L1504), [editor_view.rs:1648](../apps/margen/src/editor_view.rs#L1648)) | No | En fuentes mono o temas cálidos, `weight(600)` sin color semántico (`md_bold`) tiene bajo destaque visual (ver ref 1 y 3). |
| **Cursiva (`*...*`)** | Sí (`Inline::Emphasis`) | Sí (`Syntax::Italic`) | Solo `.italic()` sobre `text_normal` ([reading.rs:1499](../apps/margen/src/reading.rs#L1499), [editor_view.rs:1649](../apps/margen/src/editor_view.rs#L1649)) | No | Rune usa la itálica de la familia o synthetic oblique (`Span::italic`). Puede recibir color semántico (`md_italic`) sin tocar `core-markdown`/`core-editor`. |
| **Subrayado** | **No** (no es CommonMark/GFM; `<u>` llega como `Inline::Html`) | **No** | Se muestra literal `<u>...</u>` en mono tenue (Reading) o texto plano (Live). | No | **Límite de formato y seguridad:** Markdown estándar no tiene sintaxis nativa de subrayado y Margen **no debe ejecutar ni interpretar HTML crudo arbitrario**. Documentar explícitamente como fuera de alcance salvo decisión futura de producto (propuesta, no decisión). |
| **Tachado (`~~...~~`)** | Sí (`Inline::Strike`) | Sí (`Syntax::Strike`) | `strikes` con color `text_muted` en ambos modos, pero el **texto** tachado sigue en `text_normal` (sin atenuación propia). | No | Rune soporta `strikes` + `Span::color(...)`; puede estilizarse con `md_strike` (o `text_muted`) sin tocar `core-*`. |
| **Resaltado (`==...==`)** | **NO soportado** (`pulldown-cmark` sin parser de `==...==` → sale literal `==texto==` en Reading!) | **Sí** (`Syntax::Highlight` en `core-editor`) | **Asimetría grave:** en Live pinta `bg(theme.accent.alpha(0.18))` (que mezcla highlight con color de marca); en Reading sale literal `==texto==` (ver `01` vs `03` y `21` vs `22`). | No | Corregir color en Live **sí** cabe en `apps/margen` + `core-config` (`md_highlight_bg`). Paridad en Reading requiere añadir `Inline::Highlight` en `crates/core-markdown` (extensión segura de `==...==` ya usada por Study cloze, sin HTML crudo ni reescritura de `.md`). |
| **Links y Wikilinks** | Sí (`Inline::Link`, `Inline::WikiLink`) | Sí (`Syntax::Link`, `Syntax::WikiLink`) | Color `theme.link` + subrayado siempre activo; links rotos en `text_muted` (+ itálica en Reading). | Sí (`link`), pero no `link_unresolved` | En `reading.rs:1527/1635` y `editor_view.rs:1661/1674` funciona bien; añadir fallback limpio para enlaces no resueltos. |
| **Tags (`#tag`, `#a/b` y frontmatter)** | Sí (`Inline::Tag` y `PropertyValue::List`) | Sí (`Syntax::Tag`) | Reading cuerpo: pill `size(11.5)` fijo + `accent` sobre `accent.alpha(0.10)`. Frontmatter `tags` ([reading.rs:352](../apps/margen/src/reading.rs#L352)): pill gris `tint` + `text_normal` (¡no reconoce que la propiedad `tags` contiene tags!). Live: `accent` sobre `accent.alpha(0.10)`. | No (atado a `accent`) | 1) En dark mode, `accent` sobre `accent.alpha(0.10)` en luz lineal baja el contraste (`4.07:1` en Obsidian Dark: falla AA!). 2) Frontmatter `tags` debería usar `md_tag_text` + `md_tag_bg` (como en ref 1). |
| **Código inline y bloques** | Sí (`Inline::Code`, `BlockKind::CodeBlock` + `highlight_code`) | Sí (`Syntax::InlineCode`, `in_code` + `reading::code_spans`) | Inline: `code_size (13)` fijo + `text_normal` sobre `code_bg` (invisible dentro de callouts oscuros!). Bloques: `code_ink` solo usa `accent`, `link` y `warning` ([reading.rs:913-930](../apps/margen/src/reading.rs#L913-L930)), provocando que en Gruvbox keywords, strings y números sean todos amarillos. | Solo `code_bg` | `core-markdown::highlight_code` ya emite 12 `TokenKind` distintos! Solo falta mapearlos en `apps/margen` a roles de sintaxis/semántica en lugar de colapsarlos a 3 colores. |
| **Citas (`>`) y Callouts (`> [!type]`)** | Sí (`BlockKind::Quote`, `BlockKind::Callout`) | `Syntax::Quote` + `callout_opener` local en `editor_view.rs` | **Múltiples brechas:** 1) `callout_style` ([reading.rs:737-750](../apps/margen/src/reading.rs#L737-L750)) usa 6 hex pastel fijos para dark **y** light → **falla AA en Light (`1.87:1`-`2.53:1`) y en Dark wash (`3.07:1`-`4.19:1`)**. 2) Reading pinta título de callout en `text_normal` monocromático, mientras Live lo pinta en `tone`. 3) En Live, `Syntax::Quote` oculta `> ` con `Color::TRANSPARENT` en vez de `CONCEALED_SIZE` → crea falsa sangría en la primera línea del párrafo (ver `03`, `16`, `19b`). | No | Todo solucionable en `apps/margen` + `core-config` sin tocar `core-markdown`/`core-editor`. |
| **Tablas (GFM)** | Sí (`BlockKind::Table`) | Solo atenuación de pipes `\|` y fila `---` ([editor_view.rs:1756](../apps/margen/src/editor_view.rs#L1756)) | Reading: tabla estructurada con `TABLE_SIZE = 13.0` fijo, columnas interiores atenuadas a `text_muted` ([reading.rs:1003-1007](../apps/margen/src/reading.rs#L1003-L1007), decisión rara que apaga columnas centrales de datos!). Live: pipes crudos sin render tabular (límite de `TextEdit` de Rune, que no soporta grids embebidos). | No | En Reading: escalar `table_text` con `note_size`, quitar la atenuación arbitraria de columnas intermedias (todas `text_normal`; encabezados `600`), y dar a `table_header_bg` / `border` separación clara (ver ref 1 y 3). En Live: mantener pipes atenuados (límite de plataforma documentado). |

---

### 5. Sistema de color semántico, Gruvbox Material Dark Hard (verde) y Theme Studio

#### 5.1 Principios de diseño (aplicando Taste al sistema visual de herramienta)

- **Menos decoración, más jerarquía real:** eliminar rayas de acento en chrome (§3) y mover la riqueza cromática **al documento** (donde el ojo lee y estudia: encabezados H1-H6, énfasis, código, tags, enlaces y callouts), tal como muestran las referencias 1-3.
- **No convertir todo en verde:** en `gruvbox-material-dark-hard`, el **verde material (`#a9b665`)** es el **acento interactivo y de marca** (botones primarios, switches, sliders, checkboxes, cursor, tags, H4, cursiva); el resto del Markdown usa la paleta completa de Gruvbox Material (coral `#ea6962`, naranja `#e78a4e`, amarillo `#d8a657`, aqua `#7daea3`, salvia `#89b482`, rosa `#d3869b`) para que cada rol se reconozca de un vistazo.
- **Compatibilidad estricta hacia atrás:**
  - Mantener intactos los IDs `"obsidian-dark"`, `"obsidian-light"` y `"gruvbox-material-dark-hard"` y las 12 claves existentes bajo `[colors]`.
  - **No alterar** la paleta base de `obsidian-dark` ni `obsidian-light` en sus 12 tokens actuales; sus nuevos tokens Markdown nacen con defaults sobrios/armónicos con Obsidian, pero 100% configurables si el usuario crea un tema custom en Theme Studio o TOML.
  - Cualquier `.app/themes/<name>.toml` existente que solo defina `[colors]` (o un subconjunto) sigue cargando **sin warnings**, heredando los tokens Markdown desde su `base` (o derivándolos por fallback determinístico).

#### 5.2 Tokens propuestos y tabla de contraste WCAG 2.1 AA (verificada en luz lineal)

Proponer una tabla opcional **`[markdown]`** en los archivos de tema (`.app/themes/<name>.toml`): y campos `Option<Rgba>` o valores resueltos con fallback en `core_config::Theme`: con **14 tokens semánticos granulares** (12 ya existentes en `[colors]` + 14 en `[markdown]` = 26 totales, agrupados limpiamente):

| Token (`[colors]` / `[markdown]`) | Gruvbox Material Dark Hard (propuesto) | Contraste en `#1d2021` (lineal) | Obsidian Dark (default) | Obsidian Light (default) | Fallback cuando un tema custom lo omite |
|---|---|---|---|---|---|
| `colors.accent` | **`#a9b665`** (Material Green) | **7.47:1 AAA** (`on_accent` dark **8.12:1**) | `#a88bfa` (sin cambio) | `#7852ee` (sin cambio) | `base.accent` |
| `colors.link` | `#7daea3` (Material Aqua) | **6.60:1 AA** | `#a88bfa` (sin cambio) | `#7852ee` (sin cambio) | `base.link` |
| `markdown.title` | `#d4be98` *(o `#ea6962` opcional)* | **9.07:1 AAA** | `#dadada` | `#222222` | `colors.text_normal` |
| `markdown.h1` | **`#ea6962`** (Coral) | **5.23:1 AA** | `#dadada` | `#222222` | `colors.text_normal` |
| `markdown.h2` | **`#e78a4e`** (Orange) | **6.36:1 AA** | `#dadada` | `#222222` | `colors.text_normal` |
| `markdown.h3` | **`#d8a657`** (Yellow) | **7.43:1 AAA** | `#dadada` | `#222222` | `colors.text_normal` |
| `markdown.h4` | **`#a9b665`** (Green) | **7.47:1 AAA** | `#dadada` | `#222222` | `colors.text_normal` |
| `markdown.h5` | **`#89b482`** (Sage) | **6.96:1 AA** | `#b3b3b3` | `#5c5c5c` | `colors.text_muted` |
| `markdown.h6` | **`#d3869b`** (Rose) | **5.98:1 AA** | `#b3b3b3` | `#5c5c5c` | `colors.text_muted` |
| `markdown.bold` | **`#e78a4e`** (Warm orange) | **6.36:1 AA** | `#ececec` | `#161616` | `colors.text_normal` |
| `markdown.italic` | **`#a9b665`** (Soft green) | **7.47:1 AAA** | `#d0d0d0` | `#383838` | `colors.text_normal` |
| `markdown.code_text` | **`#89b482`** (Aqua code) | **6.96:1** / **6.26:1** en `code_bg` | `#c4b5fd` (**7.77:1** en `code_bg`) | `#5b3fd4` (**6.20:1** en `code_bg`) | `colors.text_normal` |
| `markdown.tag_text` | **`#a9b665`** | **6.15:1** en pill `#2c2f30` / **5.35:1** en wash `0.06` | `#a88bfa` (**5.29:1** en `#2a2a2a`) | `#623ce0` (**5.59:1** en `#f0ecfe`) | `colors.accent` |
| `markdown.highlight_bg` | **`#453a22`** (sólido warm) | `text_normal` sobre hl: **6.18:1 AA** | `#463b1f` (**7.88:1**) | `#fde89a` (**13.02:1**) | derivado oscuro/claro cálido (NO `accent.alpha`) |
| `markdown.quote_border` | **`#89b482`** | **6.96:1** | `#a88bfa` | `#7852ee` | `colors.accent` |
| `markdown.list_marker` | `#a89984` | **5.90:1 AA** | `#858585` | `#767676` | `colors.text_muted` |

**Corrección obligatoria de tonos semánticos de Callouts (dark vs light, AA ≥ 4.5:1 incluso sobre su propio wash al 6-8%):**
- **Dark** (on `#1d2021`/`#1e1e1e` + `0.06` wash): `info #8ab4f8` (Gruvbox `#7daea3` **4.91:1**), `tip #89b482` (**5.13:1**), `success #a9b665` (**5.35:1**), `warning #d8a657` (**5.34:1**), `danger #f28b82` (**5.06:1**: evita que `#ea6962` caiga a `4.16:1` sobre wash!), `abstract #7dc4c4` (**5.74:1**), `quote theme.text_muted` (**5.90:1**).
- **Light** (on `#ffffff` + `0.06` wash): `info #2563eb` (**4.92:1**), `tip #0f766e` (**5.19:1**), `success #15803d` (**4.78:1**), `warning #9a5b00` (**5.16:1**), `danger #c62828` (**5.33:1**), `abstract #0e7490` (**5.08:1**), `quote theme.text_muted` (**6.69:1**).
- Con estos tonos verificados, **Reading view puede pintar el título del callout en `tint`** (paridad con Live Preview y con ref 2-3) manteniendo AA en ambos temas.

#### 5.3 Theme Studio: controles granulares sin mezcla de marca

1. **Separación en sub-pestañas o secciones claras dentro de Studio** ([settings/palette.rs:546-561](../apps/margen/src/settings/palette.rs#L546-L561)):
   - **Tab/Filtro `Interface` (12 tokens actuales):** Surfaces, Text, Accent & links, Borders & states.
   - **Tab/Filtro `Markdown` (14 tokens nuevos):** Headings (`Title`, `H1`-`H6`), Emphasis & inline (`Bold`, `Italic`, `Inline code`, `Highlight`, `Tags`), Structure (`Quote border`, `List markers`).
   - Cada fila de texto en Markdown muestra su **contrast pill AA** calculado contra `bg_primary` (o `code_bg` para `code_text`, y `text_normal` sobre `highlight_bg` para `highlight_bg`).
   - **`Live preview` enriquecida** ([settings/palette.rs:269-426](../apps/margen/src/settings/palette.rs#L269-L426)): sustituir líneas grises genéricas por barras que reflejen `h1`, `h2`, `bold`, `italic`, `code_text`, `tag_text`, `highlight_bg` y `quote_border` en vivo.
   - **Picker `QUICK_COLORS`** ([settings/picker.rs:20-22](../apps/margen/src/settings/picker.rs#L20-L22)): actualizar los swatches sugeridos con muestras limpias (incluyendo `#a9b665`, `#ea6962`, `#e78a4e`, `#d8a657`, `#7daea3`, `#d3869b`, `#a88bfa`, `#7852ee`) y asegurar que ningún control del chrome de Settings mezcle el color de marca con los estados neutros del formulario (`focus_border` permanece neutro `text_faint`).

---

### 6. Defectos de UX (observados vs inferidos)

#### 6.1 Observados directamente (con evidencia)

1. **[P0: Escala rota al subir `editor.font_size`]** En `23_specimen_scale20_1500.png` (`font_size = 20`, `ui_font_size = 15`), **H3 (`18 px`) y H4 (`16 px`) quedan más pequeños que el texto normal (`20 px`)**, `#tag` queda diminuto (`11.5 px`), `inline_code` (`13 px`) y tablas (`13 px`) se encogen visualmente, y las filas de explorer (`24 px`) y status bar (`24 px`) aprietan el texto.
2. **[P0: Contraste insuficiente en Callouts y Tags]** Confirmado matemáticamente y visible en `05_light_reading_1500.png` / `15` / `21`: `reading::callout_style` usa hex de tema oscuro en tema claro (**`1.87:1`-`2.53:1` FAIL AA**), y en `reading.rs:1554-1564` / `editor_view.rs:1663-1665` las pills de `#tag` usan `accent` sobre `accent.alpha(0.10)` en luz lineal (**`4.07:1` en Obsidian Dark FAIL AA**).
3. **[P0: Rayas decorativas de acento #4, #5 y duplicados]** Verificadas en `01`-`07`, `18_palette_900.png` y `19b_tabs_many_900_f4.png`: pestaña activa (`workspace.rs:339`), archivo seleccionado (`sidebar.rs:597`), ribbon activo (`ribbon.rs:55`), fila seleccionada en palette (`palette.rs:414`).
4. **[P1: Asimetría `==highlight==` Reading vs Live]** Verificada en `01`/`21` vs `03`/`22`: Live Preview resalta `==texto==`, pero Reading View imprime los signos literales `==texto==`.
5. **[P1: Sangría fantasma en citas/callouts en Live Preview]** Verificada en `03_gruvbox_live_es_1500.png`, `16_callouts_live_1500.png` y `19b_tabs_many_900_f4.png`: la 1.ª línea de un párrafo dentro de `>` aparece desplazada a la derecha respecto a las líneas envueltas siguientes porque `Syntax::Quote` usa `Color::TRANSPARENT` en lugar de `CONCEALED_SIZE` ([editor_view.rs:1679-1681](../apps/margen/src/editor_view.rs#L1679-L1681)).
6. **[P1: Inconsistencia visual en Callouts y `inline_code` dentro de Callouts]** En Reading (`01`, `15`, `21`), el título de callout es monocromático (`text_normal`), mientras en Live (`03`, `16`, `22`) es coloreado; además `inline_code` dentro de un callout oscuro pierde casi por completo su fondo `code_bg` (`#282828` sobre wash `#262828`).
7. **[P1: `tabs-many` recorta el botón `×` de la pestaña activa a `900×600`]** Verificada en `19b_tabs_many_900_f4.png`: la pestaña activa `2026...` hace scroll hasta quedar parcialmente recortada en el borde derecho del `tab-list`, ocultando su `×`.
8. **[P1: Bloques de código en Gruvbox son casi monocromáticos amarillos]** Verificada en `21_specimen_reading_1500.png` y `22_specimen_live_1500.png`: `reading::code_ink` ([reading.rs:913-930](../apps/margen/src/reading.rs#L913-L930)) mapea Keywords, Strings y Numbers todos hacia tonos amarillos/ámbar (`accent` + `warning`).
9. **[P2: Frame 0 de layout en ventanas `< 1200 px`]** Verificada en `09_studio_900.png` vs `09b_studio_900_f4.png` y `17_split_900.png` vs `17b_split_900_f4.png`: antes del primer callback `on_layout`, `window_width` asume `1500.0` y `pane.width == 0.0`, generando un frame transitorio desbordado.
10. **[P2: Columnas centrales atenuadas en tablas de Reading]** En `01_gruvbox_reading_1500.png` y [reading.rs:1003-1007](../apps/margen/src/reading.rs#L1003-L1007), las columnas intermedias (`Meaning`) se pintan en `text_muted` mientras primera y última van en `text_normal`, debilitando la legibilidad de tablas de 3+ columnas.

#### 6.2 Inferidos (a confirmar con prueba interactiva o pruebas adicionales)

- **Edición en vivo de tablas y notas muy anchas con `line_width = 760 px`:** al subir `note_size` a `17 px` y `table_text` a `~15.5 px`, tablas con 5+ columnas en un split `900×600` (pane de ~280 px) envolverán agresivamente; necesita prueba headless de tabla de 4-5 columnas en `split` a `900×600`.
- **Frontmatter `tags` en modo edición de Properties:** al darle color semántico (`md_tag_text` / `md_tag_bg`) a la fila `tags` en vista de lectura de Properties ([reading.rs:333-370](../apps/margen/src/reading.rs#L333-L370)), los enlaces `[[...]]` dentro de listas deben seguir usando `theme.link` + `accent_soft` (o pill neutro) para no confundirse con tags.
- **Settings global search (`settings/search.rs`):** al agregar tokens Markdown a Theme Studio, conviene indexar sus nombres/palabras clave (EN/ES: `heading`, `encabezado`, `bold`, `negrita`, `highlight`, `resaltado`) o al menos un resultado que salte a Studio para mantener descubribilidad por teclado.

---

### 7. Hallazgos de código y arquitectura (separación `core-*` vs `apps/margen`)

1. **Separación Rune / Core intacta:** `crates/core-config` no depende de Rune y mantiene colores como `Rgba` sRGB; `apps/margen/src/theme.rs` realiza la conversión a luz lineal (`convert()`). El plan de tokens Markdown preserva esta frontera al 100% y mantiene la compilación `wasm32-unknown-unknown` de `core-config`.
2. **Compatibilidad TOML en `crates/core-config/src/theme.rs`:**
   - `Theme::to_toml(base)` ([crates/core-config/src/theme.rs:329](../crates/core-config/src/theme.rs#L329)) escribe únicamente los tokens que difieren de `base`. Si se añade `pub markdown: MarkdownColors` (con `Option<Rgba>` o valores por preset + comparación contra `base.markdown`), los archivos `.app/themes/*.toml` siguen siendo mínimos, legibles y compatibles con versiones anteriores.
   - `load_theme_with_base` ([crates/core-config/src/theme.rs:372](../crates/core-config/src/theme.rs#L372)) solo lee `[colors]` hoy y emite warning de clave desconocida para cualquier otra tabla raíz. Al registrar la tabla opcional `[markdown]` mediante `reader::table(&mut warnings, "", &mut root, "markdown")`, los temas viejos sin `[markdown]` cargan con 0 warnings y los nuevos sobrescriben solo los roles que nombren.
3. **Duplicación de tamaños de encabezado en `apps/margen`:** `editor_view::heading_size` ([editor_view.rs:1462](../apps/margen/src/editor_view.rs#L1462)) llama directo a funciones libres `theme::h1()..h6()` en lugar de `theme.heading(level)` ([theme.rs:347](../apps/margen/src/theme.rs#L347)). Centralizar todo en `Theme::heading(&self, level)` y `Theme::note_title(&self)` (ambas escaladas con `self.note_size`) elimina la divergencia entre Live Preview y Reading View.
4. **Doble línea redundante encontrada en `settings/mod.rs`:** `self.settings.pending_focus = None;` aparece duplicado consecutivamente en [settings/mod.rs:791-792](../apps/margen/src/settings/mod.rs#L791-L792) y [settings/mod.rs:806-807](../apps/margen/src/settings/mod.rs#L806-L807) (cleanup menor).
5. **Confirmación de alcance sin tocar motores compartidos ni guardado Markdown:**
   - **SÍ se puede implementar 100% en `crates/core-config` + `apps/margen` (sin tocar `core-editor`, `core-vault`, `core-index`, `core-sync`, ni el formato/guardado de `.md`):**
     - Escala relativa (`note_size`, `ui_size`, encabezados, tablas, tags, checkboxes, alturas de chrome, preview width).
     - Eliminación de rayas decorativas (#4, #5, ribbon, palette, graph depth, study reveal-rule).
     - Gruvbox Material Dark Hard con acento verde + paleta semántica completa.
     - Tabla `[markdown]` en `core-config::Theme` + fallbacks + `to_toml` + Theme Studio con pestaña `Markdown` y contraste AA.
     - Color semántico en `reading.rs` y `editor_view.rs` para título, H1-H6, negrita, cursiva, tachado, código inline, bloques de código (`code_ink`), tags (cuerpo + frontmatter `tags`), citas, callouts (AA dark & light) y `highlight_bg` en Live Preview.
     - Fix de sangría fantasma de `>` en Live Preview (`CONCEALED_SIZE` en `editor_view.rs:1680`) y scroll del tab activo en `tabs-many`.
   - **Único ítem que requiere un cambio mínimo en `crates/core-markdown` (opcional, sin tocar guardado `.md` ni `core-editor`):**
     - Paridad de `==highlight==` en **Reading View** (añadir `Inline::Highlight(Vec<Inline>)` en `core-markdown/src/model.rs` y `parse.rs`). Puede ir como tarea P2 separada si el sprint quiere limitar cambios estrictamente a `core-config` + `apps/margen`.

---

### 8. Backlog breve y priorizado para Opus (Desktop Native)

#### P0: Escala proporcional, eliminación de rayas y Gruvbox verde semántico

1. **Escala tipográfica y de chrome proporcional (`crates/core-config` + `apps/margen`)**
   - **Archivos:** [settings.rs:141-151, 425-438](../crates/core-config/src/settings.rs#L141-L151), [theme.rs:340-374, 650-805](../apps/margen/src/theme.rs#L340-L374), [editor_view.rs:1462-1471](../apps/margen/src/editor_view.rs#L1462-L1471), [reading.rs:790-872, 986-1015, 1485-1565](../apps/margen/src/reading.rs#L790-L872), [sidebar.rs:298-303, 557](../apps/margen/src/sidebar.rs#L298-L303), [statusbar.rs:83-105](../apps/margen/src/statusbar.rs#L83-L105), [wikilinks.rs:17-25, 444-468](../apps/margen/src/wikilinks.rs#L17-L25).
   - **Cambios:** defaults `editor.font_size = 17.0`, `line_height = 1.6`, `line_width = 760.0`, `appearance.ui_font_size = 14.0`, `code_font_size = 14.5`; escalar `note_title` (`1.85×`), `h1..h6` (`1.70/1.42/1.22/1.08/1.00/0.94×`), `table_text` (`0.92×`, quitar atenuación de columnas centrales), `#tag` (`0.85×`), `task_marker` (`0.92×`), `bullet_dot` (`0.32×`), y derivar `tree_row_height` / `status_height` / `menu_row_height` desde `ui_size`.
   - **Aceptación:** con `editor.font_size = 20.0` y `ui_font_size = 16.0`, se cumple estrictamente `note_title > h1 > h2 > h3 > h4 >= note_size` y ninguna fila del árbol ni la barra de estado corta texto; a `900×600` (`split`, `tabs-many`, `settings-es`, `palette-commands`) no hay overflow ni solapamiento.

2. **Eliminar todas las barras/rayas decorativas de acento (#4, #5 y duplicados)**
   - **Archivos:** [workspace.rs:339-352](../apps/margen/src/workspace.rs#L339-L352), [sidebar.rs:597-606](../apps/margen/src/sidebar.rs#L597-L606), [ribbon.rs:55-64](../apps/margen/src/ribbon.rs#L55-L64), [palette.rs:414-423](../apps/margen/src/palette.rs#L414-L423), [graph/view.rs:660-663](../apps/margen/src/graph/view.rs#L660-L663), [study/view.rs:621](../apps/margen/src/study/view.rs#L621), [tab_menu.rs:112-121](../apps/margen/src/tab_menu.rs#L112-L121), y actualizar aserción en [tests.rs:3354](../apps/margen/src/tests.rs#L3354).
   - **Aceptación:** cero barras `2-3 px` de acento en pestañas, árbol de archivos, ribbon, command palette y graph depth; `Current::Page`, `focus_selected`, anillo de foco neutro (`>= 3:1`), pane activo vs inactivo en split y rails de citas/callouts siguen intactos y verificados por tests headless.

3. **Tokens semánticos `[markdown]` en `core-config` + Gruvbox Material Dark Hard verde**
   - **Archivos:** [crates/core-config/src/theme.rs](../crates/core-config/src/theme.rs), [apps/margen/src/theme.rs](../apps/margen/src/theme.rs), [apps/margen/src/reading.rs](../apps/margen/src/reading.rs), [apps/margen/src/editor_view.rs](../apps/margen/src/editor_view.rs).
   - **Cambios:** actualizar `gruvbox_material_dark_hard().accent = #a9b665` (conservando ID `"gruvbox-material-dark-hard"` y sin tocar base de `obsidian-dark` / `obsidian-light`); añadir `MarkdownColors` (tabla opcional `[markdown]` en TOML con los 14 tokens de §5.2 y fallback determinístico a `base`/`colors`); aplicar en Reading + Live Preview + Properties `tags` pills; arreglar `reading::callout_style` (paleta AA dark y light + título coloreado en Reading) y `reading::code_ink` (usar variedad semántica en código en vez de colapsar todo a amarillo).
   - **Criterio de contraste (test unitario obligatorio en `theme.rs`):** para los 3 presets (`obsidian-dark`, `obsidian-light`, `gruvbox-material-dark-hard`), todos los tokens de texto Markdown (`title`, `h1..h6`, `bold`, `italic`, `list_marker`, `link`) ≥ **4.5:1** sobre `bg_primary`; `code_text` ≥ **4.5:1** sobre `code_bg`; `tag_text` ≥ **4.5:1** sobre su pill compositada en luz lineal; `text_normal` ≥ **4.5:1** sobre `highlight_bg`; todos los tonos de callout ≥ **4.5:1** sobre su wash en dark **y** light; `on_accent` sobre `accent`/`accent_hover`/`accent_press` ≥ **4.5:1**.
   - **Compatibilidad y Wasm:** test de carga de `.toml` antiguo solo con `[colors]` (0 warnings, hereda `[markdown]` del `base`) + `cargo check -p core-config --target wasm32-unknown-unknown`.

#### P1: Theme Studio granular, Live Preview y pulido de interacción

4. **Theme Studio: pestaña `Interface` / `Markdown` y vista previa rica**
   - **Archivos:** [settings/palette.rs](../apps/margen/src/settings/palette.rs), [settings/picker.rs](../apps/margen/src/settings/picker.rs), [settings/themes.rs](../apps/margen/src/settings/themes.rs), [settings/search.rs](../apps/margen/src/settings/search.rs), [i18n.rs](../apps/margen/src/i18n.rs).
   - **Cambios:** exponer los 14 tokens `[markdown]` en Theme Studio bajo una sección/tab dedicada (separada de los 12 tokens de chrome), con `contrast_pill` evaluado contra la superficie correcta de cada rol, `Live preview` pintando encabezados/énfasis/código/tags reales, reset individual/global contra `base`, persistencia diff-only en `.app/themes/<id>.toml`, y etiquetas EN/ES completas.
   - **Aceptación:** crear tema custom basado en Gruvbox, editar `markdown.h1` y `markdown.bold` con teclado y ratón en `1500×844` y `900×600`, guardar y recargar verificando que el `.toml` solo escribe las claves modificadas y conserva `base = "gruvbox-material-dark-hard"`.

5. **Arreglos de fidelidad en Live Preview y `tabs-many`**
   - **Archivos:** [editor_view.rs:1679-1681](../apps/margen/src/editor_view.rs#L1679-L1681), [workspace.rs:215-228, 354-428](../apps/margen/src/workspace.rs#L215-L228), [reading.rs:1485-1495](../apps/margen/src/reading.rs#L1485-L1495).
   - **Cambios:** ocultar `Syntax::Quote` inactivo con `CONCEALED_SIZE` (igual que el resto de marcadores) para eliminar la sangría fantasma en la 1.ª línea de citas/callouts en Live Preview; dar a `inline_code` un contraste de superficie perceptible también dentro de callouts (`bg_elevated`/`code_bg` con borde sutil o mezcla adaptativa); corregir el scroll horizontal de `tab-list` en `tabs-many` para revelar la pestaña completa incluido su botón `×` (y corregir el `window_width` inicial en frame 0 si es posible desde `Cx`).
   - **Aceptación:** capturas `--frames 4` de `callouts`, `callouts-reading` y `tabs-many` a `900×600` y `1500×844` sin sangría fantasma ni botón `×` recortado.

#### P2: Paridad de `==highlight==` en Reading (opcional, toca `core-markdown`)

6. **Soporte de `==highlight==` en Reading View (`crates/core-markdown` + `apps/margen`)**
   - **Archivos:** [crates/core-markdown/src/model.rs](../crates/core-markdown/src/model.rs), [crates/core-markdown/src/parse.rs](../crates/core-markdown/src/parse.rs), [apps/margen/src/reading.rs:1481-1600](../apps/margen/src/reading.rs#L1481-L1600).
   - **Cambios:** añadir `Inline::Highlight(Vec<Inline>)` (respetando escapes `\==` y omitiendo verbatim/code/math) y renderizar con `Span::bg(theme.md_highlight_bg, ...)` en Reading View, logrando paridad total con Live Preview sin tocar la escritura de archivos `.md` ni permitir HTML crudo.
   - **Aceptación:** tests en `core-markdown` (incluyendo `wasm32-unknown-unknown`) + captura de `Overview.md` mostrando `==highlighted text==` resaltado en Reading y Live con ≥ 4.5:1 de contraste.

---

### Verificación ejecutada en esta auditoría

- **Ejecutado (read-only):** 26 capturas headless con `./target/debug/margen` en un directorio temporal sobre bóvedas sintéticas (`1500×844`, `1200×750`, `900×600`, `--frames 1` y `--frames 4`, EN/ES, Gruvbox / Obsidian Dark / Obsidian Light, Reading / Live / Studio / Picker / Split / Tabs / Palette / Properties / Callouts / Wikilink Preview); script Python de verificación WCAG 2.1 en luz lineal; `git status -s` confirmado vacío al cierre.
- **No ejecutado por restricción read-only / base compartida:** no se ejecutó `cargo test` ni `cargo check --target wasm32-unknown-unknown` para no tocar `target/` compartido ni ejecutar suites con escritura sobre fixture; tampoco se tocó la instancia nativa interactiva del usuario.

## Lector web

Auditado sobre el checkout principal (`21b485a`, que ya integra los cambios de ambos Opus y ajustes estrechos; `git status` limpio, ningún archivo versionado modificado). Alcance exclusivo: lector estático React/Vite de GitHub Pages ([apps/margen-web-next](../apps/margen-web-next)), móvil primero, sin sync ni edición y sin tocar `apps/margen-web` (Rune).

---

### 1. Entorno de verificación y revalidación de regresiones

#### Nota de herramienta de navegador
Se intentó usar `preview_*` en pestaña incógnita aislada, pero dos pasos fallaron por ventana de escritorio oculta:
- `preview_resize`: `"Preview automation resize failed: The desktop did not draw the page at the new size. Show or restore the T3 Code window and try again."`
- `preview_snapshot`: `"Preview automation snapshot failed: The browser is not producing screenshot frames. For a desktop tab, show or restore the T3 Code window and try again."`

Se cerró la pestaña y se ejecutó un **Brave headless aislado** (`Brave Origin 158.1.100.62`, perfil temporal efímero, cero datos de usuario) vía CDP contra el **build de producción** (`vite build` a directorio temporal) servido estáticamente bajo el subpath **`/margen/`** (`http://127.0.0.1:4179/margen/`).

#### Matriz revalidada (`npm test`, `typecheck`, y navegador real)
- **Unit & tipos**: `npm --prefix apps/margen-web-next test` (`6/6 pass`) y `npm --prefix apps/margen-web-next run typecheck` OK.
- **Startup y WASM perezoso** (`390×844` dark, `?n=Welcome.md#token=TOKEN_SINTETICO&repo=a/b`):
  - Fragmento `#token=...` eliminado en arranque (`hashCleared: true`).
  - **0 peticiones `.wasm` ni `indexWorker`** en carga inicial (solo 4 recursos: `index.js`, `index.css`, `markdown.js`, `Welcome.js`).
- **Overflow y objetivos táctiles (`>= 44×44px`)**:
  - `overflowX: false` y `smallTargets: []` en `320×568`, `390×844`, `768×1024` y `1280×800` (claro y oscuro).
  - Tablas (`index/active-projects.md`) y bloques de código (`Markdown kitchen sink.md`) desplazan localmente dentro de `.table-scroll` y `pre` con `tabindex="0"` dinámico sin mover la página.
- **Sheets, Outline, Historial y Scroll**:
  - **Files (`390×844` y `390×380`)**: abre sobre dock sin solapar (`overlapsDock: false`, `scrollerHeight: 264px` a altura 380), aplica `inert` al lector, mueve foco al árbol (`rowHeight: 44px`), `Escape` cierra y devuelve foco al botón `Files` del dock.
  - **Outline (`390×844`)**: salto a `#why-keep-this-page` actualiza URL, scrollea a `y=1453`, **fija** `"Why keep this page"` como `aria-current="location"`, y `Back` restaura exactamente `y=0` habilitando `Forward`.
  - **Backlinks (`index/active-projects.md`)**: carga 12 menciones agrupadas al llegar al fondo, clic en contexto abre `Daily/2026-08-11.md` enfocando el `a.internal` destino, y `Back` restaura exactamente `y=1558` (0px de deriva).
  - **Callout colapsado**: clic en `<summary>` (`44px` en móvil) alterna `open: false → true`.
  - **Breadcrumbs en desktop (`1280×800`)**: clic en `System & Maintenance` revela y enfoca `.row.folder` en el sidebar.
  - **Find / Switcher bajo teclado simulado (`390×380` y `320×340`)**: el panel cabe íntegro en el viewport (`panelFitsViewport: true`, lista scrollable `264px` en `390×380` y `224px` en `320×340`), aunque **se detectó un defecto de recorte en snippets a 320px** (ver §2).

---

### 2. Defectos de UX (Observados vs. Inferidos)

#### A. Observados (evidencia directa en navegador y capturas)

1. **Escala percibida pequeña y lectura plana/monocromática («se siente todo muy chiquito»)**
   - **Evidencia medida**: En [styles.css](../apps/margen-web-next/src/styles.css#L34-L39) y mediciones reales a `390×844` y `1280×800`: cuerpo `16px / 25.6px`, `code` `14px`, `th` `14px`, `td` `15px`, `.properties` `14px`, `.where-folder` `13px`, `.dock button` `13px`, `.dock-count` `12px`, `.note-meta` `13px`, filas de árbol desktop `28px` / `14px`.
   - Además, **todo el contenido Markdown comparte el mismo gris/hueso (`#dadada` / `#222222`)**: título, H1-H6, `strong`, `em`, `del`, `code` inline y `pre` no tienen color semántico propio; solo enlaces, tags y checkboxes usan el violeta de acento. Frente a las capturas de referencia de Obsidian (Gruvbox Material Dark Hard), falta respiración tipográfica, contraste jerárquico inmediato y escaneabilidad rápida en móvil.

2. **Raya vertical de acento todavía presente en Outline (patrón #5 a sustituir)**
   - **Evidencia**: [styles.css:510-535](../apps/margen-web-next/src/styles.css#L510-L535) dibuja un pseudo-elemento `.outline-list a[aria-current='location']::before` de `2px` en el borde izquierdo (visible en `390-dark-outline-sheet.png` y `1280-dark-desktop.png`).
   - *Nota positiva*: ni `.tab` ([styles.css:1499-1513](../apps/margen-web-next/src/styles.css#L1499-L1513)) ni `.row.note[aria-current='page']` ([styles.css:451-455](../apps/margen-web-next/src/styles.css#L451-L455)) tienen rayas amarillas en web-next; solo `.outline-list` arrastra la raya vertical. En Files, la fila activa usa fondo `#363636` pero texto neutro `#dadada` en lugar de texto semántico de acento.

3. **Checklist envuelto pierde sangría francesa en móvil**
   - **Evidencia**: En `390-dark-kitchen.png`, la tarea larga envuelve la segunda palabra (`"step"`) **debajo del checkbox** en vez de alinearse con el texto. Causa: [styles.css:789-810](../apps/margen-web-next/src/styles.css#L789-L810) aplica `margin-left: -1.5rem` sobre un `<li>` en flujo inline en vez de sangría francesa (`padding-left` + checkbox posicionado o `display: grid` para ítems con checkbox).

4. **Snippets de búsqueda pierden el `<mark>` resaltado a `320×340` (altura de teclado)**
   - **Evidencia**: En `320x340-dark-find-keyboard.png` buscando `"frontmatter"`, los snippets clamped a 1 línea muestran `...is the source of truth~~ The...` y `...it has an active \`status:\` in...`: **el término coincidente desaparece tras la elipsis**.
   - **Causa**: [text.ts:14](../apps/margen-web-next/src/text.ts#L14) usa `lead = 32` caracteres fijos; con `-webkit-line-clamp: 1` ([styles.css:2096-2098](../apps/margen-web-next/src/styles.css#L2096-L2098)) a 320px (~270px útiles), 32 chars de prefijo consumen toda la línea antes del `<mark>`. Además, los snippets de búsqueda muestran sintaxis cruda (`~~`, `` ` ``) mientras que Backlinks sí aplica `plainInline`.

5. **Propiedades con valores largos en `320px` quedan comprimidas en una columna estrecha**
   - **Evidencia**: En `320-dark-properties.png`, la clave `angle` comparte fila con un valor de 7 líneas (`flex: 1 1 10rem` en [styles.css:626-642](../apps/margen-web-next/src/styles.css#L626-L642)), dejando el texto en una tira estrecha a la derecha en lugar de apilarse limpio o mostrar el bloque `Properties` con jerarquía clara (título + pills para listas/tags, como en referencia Obsidian 1).

6. **Ausencia total de selector de tema y de `Gruvbox Material Dark Hard`**
   - **Evidencia**: [styles.css:2-112](../apps/margen-web-next/src/styles.css#L2-L112) solo responde a `@media (prefers-color-scheme: dark)`. El usuario no puede elegir claro/oscuro manualmente ni activar `gruvbox-material-dark-hard` (que sí existe en desktop [crates/core-config/src/theme.rs:275-291](../crates/core-config/src/theme.rs#L275-L291)) ni ajustar tamaño/colores.

7. **Tablas móviles con primera columna fija a `10rem` y sin pista visual clara de scroll**
   - **Evidencia**: En `390-dark-tables.png` y `390-dark-backlinks.png`, `.narrow .prose :is(th, td):first-child { min-width: 10rem }` ([styles.css:948-950](../apps/margen-web-next/src/styles.css#L948-L950)) más `max-width: 18rem` hace que la fila 1 de `active-projects.md` mida **298px de alto** y la cabecera `Publication` se corte en seco; la sombra radial lateral (`10px`) es casi invisible sobre `#1e1e1e`.

#### B. Inferidos (derivados de código, ergonomía móvil y uso real en celular)

1. **Parpadeo en primera pintura (FOUC) al añadir persistencia de tema si no hay boot síncrono en `<head>`**
   - [index.html](../apps/margen-web-next/index.html) carga un `<script type="module">` diferido y tiene `<meta name="theme-color">` estáticos (`#ffffff` / `#1e1e1e`) más un favicon violeta fijo. En móvil (Chrome/Safari barra de estado), cambiar de tema sin script síncrono en `<head>` provocará un flash blanco/gris oscuro y desajuste en la barra del sistema.
2. **Fatiga visual en lectura larga móvil con `16px` y `line-height: 1.6` sin control de escala**
   - En teléfonos de 360-390px a distancia de lectura de estudio, subir el cuerpo base a `17px` (o `17.5px` en móvil) con un selector discreto de tamaño (`Compact` / `Default` / `Large`) alivia directamente el «se siente todo muy chiquito» sin romper densidad en `320px`.
3. **Lectura en español / paridad de idioma planificada**: `html lang="en"` y `<article lang="en">` ([Reader.tsx:74](../apps/margen-web-next/src/Reader.tsx#L74)) están fijos en inglés; con notas en español la separación silábica/lectores de pantalla se benefician de no forzar `lang="en"` en `<article>` o seguir la preferencia.

---

### 3. Hallazgos de código y arquitectura (separados con evidencia)

1. **Error gramatical en etiqueta accesible del dock**: [App.tsx:844](../apps/margen-web-next/src/App.tsx#L844):
   - Emite `", 1 headings"` cuando `headings.length === 1` (observado en `Welcome.md`). Debe pluralizar (`heading` / `headings`).
2. **Tokenización de color de callouts con `color-mix()` y colores literales desconectados del tema**: [styles.css:969-1026](../apps/margen-web-next/src/styles.css#L969-L1026):
   - Los tonos de callout (`#7aa2f7`, `#e0b341`, `#e05252`, `#4caf7d`, `#4cc2a5`, `#54c2c2`) están hardcodeados en vez de ser tokens `--callout-*` sobrescribibles por tema (p. ej., en Gruvbox Material Dark Hard convienen los tonos cálidos Material `#7daea3`, `#d8a657`, `#ea6962`, `#a9b665`, `#89b482`).
3. **Resolución de contraste de `callout-title` en `color(srgb ...)`**:
   - `color-mix(in srgb, var(--tone) var(--callout-ink), var(--text-normal))` produce contraste dependiente del porcentaje fijo (`48%` light / `72%` dark) sobre un fondo también mezclado (`9%`). En temas personalizados con `bg-primary` o `tone` editados por el usuario, el contraste puede caer por debajo de `4.5:1` si no se calcula/valida o usa tokens explícitos.
4. **Desalineación menor de `text-faint` entre web y core desktop**:
   - En `obsidian-dark`, [styles.css:96](../apps/margen-web-next/src/styles.css#L96) usa `#999999` (`5.85:1`), mientras [core-config/src/theme.rs:242](../crates/core-config/src/theme.rs#L242) usa `#858585`; en `obsidian-light`, web usa `#6b6b6b` (`5.33:1`) y desktop `#767676`. En cambio, para `gruvbox-material-dark-hard`, [core-config/src/theme.rs:275-291](../crates/core-config/src/theme.rs#L275-L291) ya define los tokens base (`#1d2021`, `#181a1b`, `#282828`, `#3c3836`, `#d4be98`, `#a89984`, `#948576`, `link: #7daea3`) y solo tiene `accent: #d8a657` (amarillo) que pasará a verde `#a9b665` manteniendo el ID `"gruvbox-material-dark-hard"`.
5. **Propiedad `tags` en frontmatter sin pills ni semántica de tag**: [markdown.ts:34-59](../apps/margen-web-next/src/markdown.ts#L34-L59) y [Reader.tsx:19-40](../apps/margen-web-next/src/Reader.tsx#L19-L40):
   - `stripFrontmatter` aplana listas YAML con `join(', ')`, perdiendo la distinción escalar vs. lista (`tags`, `aliases`). Como resultado, `tags:` en Properties no puede renderizarse como chips/pills igual que `#tag` en el cuerpo (ni como referencia Obsidian 1).
6. **Guía de indentación en Explorer cortada por el fondo del ítem activo**: [Explorer.tsx:258](../apps/margen-web-next/src/Explorer.tsx#L258) y [styles.css:451-469](../apps/margen-web-next/src/styles.css#L451-L469):
   - `.guides span` está dentro de `.row` con `border-left: 1px solid var(--border)` igual al tono de `--item-active` (`#363636` en dark), haciendo desaparecer visualmente la guía vertical justo en la fila seleccionada (visible en `390-dark-files-sheet.png` y `1280-dark-desktop.png`).
7. **Consistencia de ruta y arquitectura zero-WASM**:
   - La arquitectura actual ([indexClient.ts](../apps/margen-web-next/src/indexClient.ts) + [indexWorker.ts](../apps/margen-web-next/src/indexWorker.ts) + `lazy(() => import('./Switcher'))`) es **ejemplar**: todo control de tema y override de color debe vivir 100% en CSS custom properties + módulo TS mínimo (`< 3 kB` gzip) sin tocar el worker WASM ni cargar dependencias pesadas.

---

### 4. Auditoría de estilos Markdown reales y límites de plataforma

| Constructo Markdown | Estado actual en `margen-web-next` | Token CSS actual | ¿Configurable hoy? | Brecha / Límite de formato o plataforma |
| --- | --- | --- | --- | --- |
| **Título de nota** (`.note-title` / H1 inicial) | Renderiza `30px` (`1.875rem`), bold `700` | `--text-normal` | No | Sin color semántico propio (`--md-title` / `--md-h1`). |
| **H1-H6** | Renderiza `h1`..`h6` con IDs slugificados (`28/24/20/17/17/17px`) | `--text-normal` | No | H4, H5 y H6 comparten tamaño (`1.0625rem`) y todos comparten color plano. |
| **Viñetas / Números** (`ul`/`ol`) | Renderiza listas anidadas; `li::marker` en `--text-faint` | `--text-faint` | No | Sin token semántico de marcador (`--md-marker`); bien estructurado en DOM. |
| **Tareas** (`- [ ]` / `- [x]`) | Checkboxes read-only estilizados (`16×16px`), texto marcado en `--text-muted` | `--accent`, `--text-muted` | No | Sin sangría francesa al envolver líneas; sin tachado opcional o token `--md-task-done`. |
| **Negrita** (`**...**`) | `<strong>` estándar del navegador (sin regla CSS propia) | Hereda `--text-normal` | No | En móvil y Gruvbox no destaca visualmente como en Obsidian (`--md-strong`). |
| **Cursiva** (`*...*`) | `<em>` estándar del navegador (sin regla CSS propia) | Hereda `--text-normal` | No | Sin color semántico (`--md-em`). |
| **Subrayado** (`<u>...</u>` / sintaxis) | **NO soportado** (`markdown.ts:261` escapa todo HTML crudo como texto literal) | Ninguno | No | **Límite de seguridad y formato**: CommonMark/GFM no tiene sintaxis nativa de subrayado y `<u>` es HTML crudo. **NO** debe permitirse HTML crudo ni reescribir Markdown. *Propuesta opcional segura*: solo si se decide en futuro, una extensión explícita acotada a `<u>...</u>` (o dejarlo fuera de alcance con token `--md-underline` documentado como *no soportado por política sin HTML crudo*). Recomiendo **no abrir HTML crudo** y declarar el límite explícitamente en UI/docs. |
| **Tachado** (`~~...~~`) | `<del>` nativo GFM (sin regla CSS propia) | Hereda `--text-normal` | No | Mismo peso visual que texto activo; conviene `--md-del` atenuado (AA `>= 4.5:1`). |
| **Resaltado** (`==...==`) | Extensión `highlight` -> `<mark>` ([markdown.ts:113-125](../apps/margen-web-next/src/markdown.ts#L113-L125)) | `--mark` (`rgba(240,198,116,...)`) | No | Color de texto hereda; necesita `--md-mark-bg` + `--md-mark-ink` verificados en AA. |
| **Links** (`[[...]]`, `[...]`, externos, rotos) | `.internal`, `a[target=_blank]`, `.unresolved` | `--accent`, `--text-muted` | No | Comparte `--accent` en vez de tener `--md-link` propio (desktop ya separa `link` de `accent`). |
| **Tags** (`#tag/sub`) | Extensión `tag` -> `<span class="tag">` | `--accent-soft` + `--accent-ink` | No | En frontmatter `tags:` NO se renderizan como pills. |
| **Código inline y bloque** | `<code>`, `<pre><code>` | `--code-bg` + `--text-normal` | No | Sin color semántico `--md-code` en inline code; **sin syntax highlighting** en bloques `pre` (límite deliberado para no arrastrar highlighters pesados/WASM al arranque). |
| **Citas** (`> ...`) | `<blockquote>` con borde izquierdo `2px solid var(--accent)` | `--accent` + `--text-normal` | No | Falta `--md-quote-border` y `--md-quote-ink` (en temas ricos el borde de cita no debe competir con foco/enlaces). |
| **Callouts** (`> [!tipo][+-]`) | `<aside>` / `<details>` con 8 grupos + íconos mask | 6 hex literales + `--callout-ink` | No | Tonos literales no adaptados a Gruvbox ni a overrides. |
| **Tablas** (GFM) | `.table-scroll > table` | `--border`, `--tint` | No | Sin tokens propios (`--table-header-bg`, `--table-stripe` opcional); ver defecto móvil de ancho/scroll. |
| **Propiedades (YAML)** | `<dl class="properties">` plano | `--text-muted`, `--text-normal`, `--accent` | No | Solo soporta `key: val` y listas planas unidas con `, `; sin pills para `tags`/`aliases`. |
| **Fórmulas / Embeds** | TeX crudo en `code.math`/`pre.math`; `![[img]]` ok | `--code-bg` | No | Sin typesetting KaTeX/MathJax (decisión documentada para peso) y `![[nota]]` cae a enlace en vez de transclusión. |

---

### 5. Propuesta de sistema visual: Gruvbox Material Dark Hard (verde), roles semánticos y personalización compacta

#### A. Principios (sin clonar Obsidian ni pintar todo de verde)
1. **Respetar temas existentes**: `obsidian-light` y `obsidian-dark` conservan sus valores neutros fieles a [crates/core-config/src/theme.rs](../crates/core-config/src/theme.rs) por defecto. Todos los tokens `--md-*` hacen fallback limpio (`var(--md-h1, var(--text-normal))`), así ningún tema no afectado cambia sin permiso.
2. **Paridad de ID y vocabulario con desktop**: usar el ID exacto **`gruvbox-material-dark-hard`** (`"Gruvbox Material Dark Hard"`), manteniendo compatibilidad con configuraciones previas.
3. **Verde con disciplina en `gruvbox-material-dark-hard`**:
   - Verde Material (`#a9b665`) para **acento interactivo, foco, archivo activo en texto, tags, cursiva, checkboxes marcados y H4**: **NO** para todos los encabezados ni bordes.
   - Jerarquía semántica cálida (inspirada en las capturas de referencia sin copiar contenido): H1 coral `#ea6962`, H2 y negrita naranja `#e78a4e`, H3 y resaltado ámbar `#d8a657`, enlaces aqua `#7daea3` (idéntico al `link` ya definido en desktop!), código inline verde-agua `#89b482`, H6 rosa suave `#d3869b`.
4. **Cero rayas decorativas (#4 y #5)**:
   - Eliminar `.outline-list a::before` (la raya lateral de 2px).
   - Señalizar selección activa en **Files** y **Outline** mediante superficie sutil (`--item-active`) + color semántico (`--item-active-ink`: `--accent` en Gruvbox, `--text-normal` con `font-weight: 600` en Obsidian) + mantener siempre `aria-current`, `aria-selected` y `:focus-visible` (`2px solid var(--focus-ring)`).

#### B. Mapa coherente de tokens y contrastes WCAG verificados (todos `>= 4.5:1` AA)

| Token CSS | Rol | `obsidian-light` (fallback) | `obsidian-dark` (fallback) | `gruvbox-material-dark-hard` (nuevo) | Contraste medido (Gruvbox) |
| --- | --- | --- | --- | --- | --- |
| `--bg-primary` | Lienzo de lectura | `#ffffff` | `#1e1e1e` | `#1d2021` | n/a |
| `--bg-secondary` | Dock, sidebars, status | `#f6f6f6` | `#262626` | `#181a1b` | n/a (paridad `core-config`) |
| `--bg-elevated` | Sheets, Find, popovers | `#ffffff` | `#2b2b2b` | `#252627` | n/a |
| `--code-bg` | Código inline / bloque | `#f5f5f5` | `#2a2a2a` | `#282828` | n/a |
| `--border` / `--border-strong` | Hairlines / bordes control | `#e4e4e4` / `#d4d4d4` | `#363636` / `#444444` | `#3c3836` / `#504945` | n/a |
| `--item-active` | Pill selección Files/Outline | `#e4e4e4` | `#363636` | `#2c2b29` | n/a |
| `--item-active-ink` | Texto ítem activo | `#222222` | `#dadada` | `#a9b665` | **6.44:1** sobre `#2c2b29` |
| `--text-normal` | Cuerpo Markdown | `#222222` (`15.91:1`) | `#dadada` (`11.93:1`) | `#d4be98` | **9.07:1** sobre `#1d2021` |
| `--text-muted` | Metadatos / claves | `#5c5c5c` (`6.69:1`) | `#b3b3b3` (`7.95:1`) | `#a89984` | **5.90:1** sobre `#1d2021` |
| `--text-faint` | Contadores / marcadores | `#6b6b6b` (`5.33:1`) | `#999999` (`5.85:1`) | `#948576` | **4.59:1** (`#1d2021`) / **> 4.8:1** (`#181a1b`) |
| `--accent` | Controles activos, checkboxes | `#7852ee` (`4.95:1`) | `#a88bfa` (`6.14:1`) | `#a9b665` | **7.47:1** (`#1d2021`) / **> 7.9:1** (`#181a1b`) |
| `--accent-ink` | Texto acento sobre `--accent-soft` | `#6440d6` (`5.66:1`) | `#bba5fc` (`6.05:1`) | `#a9b665` | **5.72:1** sobre `rgba(169,182,101,0.14)` |
| `--on-accent` | Checkmark sobre fill `--accent` | `#ffffff` | `#1e1e1e` | `#1d2021` | **7.47:1** sobre `#a9b665` |
| `--md-title` / `--md-h1` | Título de nota y H1 | `var(--text-normal)` | `var(--text-normal)` | `#ea6962` | **5.23:1** |
| `--md-h2` | H2 | `var(--text-normal)` | `var(--text-normal)` | `#e78a4e` | **6.36:1** |
| `--md-h3` | H3 | `var(--text-normal)` | `var(--text-normal)` | `#d8a657` | **7.43:1** |
| `--md-h4` | H4 | `var(--text-normal)` | `var(--text-normal)` | `#a9b665` | **7.47:1** |
| `--md-h5` | H5 | `var(--text-normal)` | `var(--text-normal)` | `#89b482` | **6.96:1** |
| `--md-h6` | H6 | `var(--text-muted)` | `var(--text-muted)` | `#d3869b` | **5.98:1** |
| `--md-strong` | Negrita (`<strong>`) | `var(--text-normal)` | `var(--text-normal)` | `#e78a4e` | **6.36:1** |
| `--md-em` | Cursiva (`<em>`) | `var(--text-normal)` | `var(--text-normal)` | `#a9b665` | **7.47:1** |
| `--md-del` | Tachado (`<del>`) | `var(--text-faint)` (`5.33:1`) | `var(--text-faint)` (`5.85:1`) | `#948576` | **4.59:1** |
| `--md-link` | Enlaces internos/externos | `var(--accent)` (`4.95:1`) | `var(--accent)` (`6.14:1`) | `#7daea3` | **6.60:1** (paridad desktop) |
| `--md-code` | Código inline (`:not(pre)>code`) | `var(--text-normal)` (`14.59:1`) | `var(--text-normal)` (`10.27:1`) | `#89b482` | **6.26:1** sobre `#282828` |
| `--md-tag` / `--md-tag-bg` | `#tag` y chips `tags:` | `var(--accent-ink)` / `var(--accent-soft)` | `var(--accent-ink)` / `var(--accent-soft)` | `#a9b665` / `rgba(169,182,101,0.14)` | **5.72:1** |
| `--md-mark-bg` | Resaltado `==...==` | `rgba(240, 198, 116, 0.45)` | `rgba(240, 198, 116, 0.22)` | `rgba(216, 166, 87, 0.24)` | **5.62:1** (`#d4be98` encima) |
| `--md-quote-border` | Borde izquierdo `<blockquote>` | `var(--accent)` | `var(--accent)` | `#7c6f64` | Discreto, sin ruido |
| `--md-marker` | Viñetas y números `li::marker` | `var(--text-faint)` | `var(--text-faint)` | `#948576` | **4.59:1** |
| `--callout-*` | Tonos callout (`info`/`warn`/`danger`/`success`/`tip`/`quote`) | Literales actuales de `styles.css` | Literales actuales de `styles.css` | `#7daea3` / `#d8a657` / `#ea6962` / `#a9b665` / `#89b482` / `#a89984` | **>= 5.2:1** base sobre `#1d2021` |

*Fallback de overrides*: si un usuario ingresa o edita un color inválido, se descarta y cae al valor del preset; si un override queda `< 4.5:1` contra `--bg-primary` (o `--code-bg` para `--md-code`), mostrar un aviso compacto de contraste (`AA` / `< 4.5:1`, igual que `contrast_pill` en desktop [palette.rs:794-800](../apps/margen/src/settings/palette.rs#L794-L800)) sin bloquear lectura.

#### C. Escala tipográfica propuesta (resolver «se siente todo muy chiquito» en móvil y desktop)

| Elemento | Actual medido (`390` / `1280`) | Propuesta Default (`--read-scale: 1`) | Escala opcional usuario (`S` / `M` / `L`) |
| --- | --- | --- | --- |
| Cuerpo `.prose` | `16px / 25.6px` (`1.6`) | **`17px / 28px` (`1.65`)** en móvil (`< 960px`); **`17px / 27.5px`** en wide | `15.5px` / `17px` / `19px` (vía `--t-body`) |
| `.note-title` / H1 inicial | `30px / 37.5px` | **`32px / 39px`** (`1.88em` móvil, `2rem` wide) | Escala proporcional (`em`) |
| H1 / H2 / H3 / H4 / H5 / H6 | `28 / 24 / 20 / 17 / 17 / 17px` | **`28 / 24 / 20.5 / 18 / 17 / 16px`** (jerarquía distinguible en los 6 niveles) | Escala proporcional |
| Código inline & `pre` | `14px` | **`15px`** inline (`0.88em`), **`14.5px / 23px`** en `pre` | Proporcional |
| Tabla (`th` / `td`) | `14px` / `15px`, `padding: 7px 12px` | **`14.5px` / `15.5px`**, `padding: 9px 12px`, `min-width: 7.5rem` en 1ª col móvil | Proporcional |
| Properties (`.properties`) | `14px` | **`15px`**, clave arriba en móvil cuando el valor supera una línea (`display: grid` en `<= 420px` o `flex-basis: 14rem`) | Proporcional |
| Checkboxes | `16×16px` (`1rem`) | **`18×18px` (`1.125rem`)** con sangría francesa `padding-left: 1.75rem` | Fijo |
| UI móvil (topbar/dock/sheets) | `.where-title: 15px`, `.where-folder: 13px`, `.dock: 13px`, `.row: 16px` | `.where-title: 15.5px`, `.row` y `.outline-list a`: **`16.5px`**, `.dock-label: 12.5px`-`13px` | Fijo accesible (`>= 44px` touch) |
| UI desktop (`>= 960px`) | `.row: 14px / 28px`, `.tab: 14px`, `.status: 13px` | `.row: 14.5px / 30px`, `.outline-list a: 14.5px`, `.tab: 14px` | Fijo |

#### D. Selector discreto y editor de colores compacto/opcional (móvil primero, cero pérdida de espacio de lectura)
- **Ubicación sin comer sitio al lector**:
  - **En móvil (`< 960px`)**: NO agregar un 4º botón al dock (mantener 3 tabs generosos en `320px`: `Files`, `Outline`, `Find`). Añadir un único botón icono discreto de **Apariencia (`Aa` / paleta)** `44×44px` en el extremo derecho del `.topbar` (junto al botón `.where`, que a 320px todavía tiene `214px` y puede prescindir del ícono de carpeta duplicado ya que `Files` está en el dock!).
  - **En desktop (`>= 960px`)**: un botón icono `32×32px` en la parte inferior del `.rail` izquierdo (misma posición habitual de Settings/Appearance en Obsidian), sin ensuciar el tabstrip ni el context bar.
- **Comportamiento del sheet/popover `Appearance` (100% opcional para leer sin configurar)**:
  - **Vista principal compacta (2 controles inmediatos)**:
    1. **Theme**: 4 chips/opciones con swatch real: `System` (Obsidian auto), `Light` (`obsidian-light`), `Dark` (`obsidian-dark`), `Gruvbox Hard` (`gruvbox-material-dark-hard`, acento verde).
    2. **Text size**: segmented `S` / `M` / `L` (default `M` = `17px`).
  - **Sección colapsable opcional (`Colors ▸`)**: cerrada por defecto para no abrumar ni competir con la lectura. Al abrirla muestra 2 grupos cortos con `<input type="color">` nativo + hex + badge de contraste AA + botón `Reset` por token y `Reset all`:
    - *Markdown*: `Headings (H1-H6)` (o `H1`, `H2`, `H3` + `H4-H6` agrupable/expandible), `Bold`, `Italic`, `Links`, `Tags`, `Inline code`, `Highlight`, `Strikethrough`, `Quote`.
    - *Surfaces & Accent*: `Background`, `Text`, `Accent`.
  - **Persistencia local y primera pintura consistente (cero FOUC, cero WASM)**:
    - Clave `localStorage`: `margen-web-next:appearance` (JSON compacto `{ theme: 'system' | 'obsidian-light' | 'obsidian-dark' | 'gruvbox-material-dark-hard', scale: 'sm' | 'md' | 'lg', colors?: Record<string, string> }`), ignorando fallos en modo privado/quota.
    - Inline `<script>` síncrono de ~25 líneas en [index.html](../apps/margen-web-next/index.html) `<head>` (antes de CSS/bundle): lee `localStorage`, aplica `data-theme`, `data-scale`, variables `--*` validadas (`/^#[0-9a-f]{6}$/i`), actualiza `color-scheme` y `<meta name="theme-color">` al color real de `--bg-primary` (`#1d2021` en Gruvbox, `#1e1e1e` en Dark, `#ffffff` en Light).
    - El panel `Appearance` se carga con `lazy(() => import('./Appearance'))` igual que `Switcher`: **0 bytes en el chunk inicial** si el usuario solo lee.

---

### 6. Backlog priorizado para Opus (Web: `apps/margen-web-next`)

#### P0: Temas persistentes, `gruvbox-material-dark-hard` (verde) y primera pintura sin flash
- **Archivos**: [index.html](../apps/margen-web-next/index.html), [src/styles.css](../apps/margen-web-next/src/styles.css), nuevo `src/theme.ts` (tipos, presets, persistencia y cálculo WCAG), [src/App.tsx](../apps/margen-web-next/src/App.tsx), nuevo lazy `src/Appearance.tsx`.
- **Qué hacer**:
  1. Definir presets `system`, `obsidian-light`, `obsidian-dark` (sin alterar sus colores default) y `gruvbox-material-dark-hard` con todos los tokens de la tabla §5.B (acento verde `#a9b665`, jerarquía semántica H1-H6, `strong`, `em`, `code`, `link`, `tag`, `del`, `mark`, callouts adaptados a Gruvbox).
  2. Agregar script síncrono en `<head>` de [index.html](../apps/margen-web-next/index.html) que aplica `data-theme`, `data-scale`, overrides hex válidos y actualiza un `<meta name="theme-color">` único gestionado (reemplazando los dos `<meta name="theme-color" media="...">` estáticos para que no prevalezcan sobre el tema elegido) antes del primer frame.
  3. Añadir disparador discreto `44×44px` en `.topbar` (móvil, retirando el ícono redundante de carpeta en `.where`) y `32×32px` al pie del `.rail` (desktop) que abre el sheet/popover lazy `Appearance`.
- **Criterios de aceptación y contraste**:
  - Recargar en `gruvbox-material-dark-hard` y en `obsidian-light` con OS en dark no produce parpadeo de fondo ni `theme-color` incorrecto.
  - En `Welcome.md` al arrancar, `0` peticiones `.wasm` / `indexWorker` y `Appearance.js` no se descarga hasta pulsar el botón.
  - Todos los tokens de texto/enlaces/tags/código/encabezados cumplen **WCAG AA >= 4.5:1** en `obsidian-light`, `obsidian-dark` y `gruvbox-material-dark-hard` (verificar con test unitario en Node sobre `src/theme.ts`).

#### P0: Escala de lectura móvil/desktop y roles tipográficos semánticos
- **Archivos**: [src/styles.css](../apps/margen-web-next/src/styles.css), nuevo `src/Appearance.tsx`.
- **Qué hacer**:
  1. Elevar escala default según §5.C: `--t-body: 1.0625rem` (`17px`, `line-height: 1.65`), `--t-ui: 0.90625rem` (`14.5px`), título `2rem`, H1-H6 diferenciados (`28/24/20.5/18/17/16px`), `code` `0.88em`, checkboxes `18×18px`, soporte `data-scale="sm" | "md" | "lg"`.
  2. Conectar cada elemento Markdown a su token `--md-*` con fallback (`h1..h6`, `strong`, `em`, `del`, `mark`, `:not(pre) > code`, `a`, `.tag`, `blockquote`, `li::marker`, `.callout`).
  3. Corregir sangría francesa en tareas (`.prose li:has(> input[type='checkbox'])` con `padding-left: 1.75rem; position: relative` y checkbox alineado a izquierda).
- **Criterios de aceptación**:
  - A `390×844` y `320×568` en `Markdown kitchen sink.md`, el texto envuelto de una tarea se alinea con la primera letra del ítem, nunca debajo del checkbox; `overflowX === false` en las 3 escalas (`S`/`M`/`L`).

#### P1: Retirar raya vertical de Outline y pulir estados activos en Files/Outline
- **Archivos**: [src/styles.css](../apps/margen-web-next/src/styles.css#L451-L535).
- **Qué hacer**:
  1. Eliminar `.outline-list a::before` y `.outline-list a[aria-current='location']::before`.
  2. Usar `background: var(--item-active); color: var(--item-active-ink); font-weight: 500` tanto en `.row.note[aria-current='page']` como en `.outline-list a[aria-current='location']`.
  3. Asegurar visibilidad de `.guides span` junto a filas activas (usar `color-mix(in srgb, var(--text-faint) 24%, transparent)` o `z-index` detrás del padding de texto) sin reintroducir ninguna barra de acento.
  4. Conservar intactos `:focus-visible` (`outline: 2px solid var(--accent)`), `aria-current` y `aria-selected`.
- **Criterios de aceptación**:
  - Cero pseudo-elementos de barra vertical/superior en `.tab`, `.row` y `.outline-list a`.
  - Contraste de `--item-active-ink` sobre `--item-active` `>= 4.5:1` en los 3 presets (en Gruvbox: `#a9b665` sobre `#2c2b29` = `6.44:1`).

#### P1: Editor compacto de overrides de color por rol (persistente local, opcional)
- **Archivos**: `src/Appearance.tsx`, `src/theme.ts`, `tests/theme.test.ts`.
- **Qué hacer**:
  1. Añadir acordeón colapsado por defecto (`Colors`) dentro de `Appearance` con controles por rol (`H1-H6`, `Bold`, `Italic`, `Links`, `Tags`, `Code`, `Highlight`, `Strikethrough`, `Quote`, más `Background`/`Text`/`Accent`), validación hex estricta, indicador de contraste `AA` / `Low` en tiempo real contra su superficie, y botones `Reset` / `Reset all`.
  2. No aceptar ni inyectar CSS arbitrario ni HTML crudo; solo valores `#rrggbb` aplicados a la whitelist de CSS custom properties `--md-*` / `--bg-*` / `--text-*` / `--accent`.
- **Criterios de aceptación**:
  - Personalizar `H1` o `Bold` actualiza la nota en vivo sin recargar, persiste tras `F5` bajo `/margen/`, y `Reset all` devuelve exactamente los defaults del preset activo.
  - Valores corruptos en `localStorage` son ignorados de forma segura (cubierto por `tests/theme.test.ts`).

#### P1: Correcciones puntuales de lectura móvil y búsqueda bajo teclado (observadas en auditoría)
- **Archivos**: [src/text.ts](../apps/margen-web-next/src/text.ts), [src/Switcher.tsx](../apps/margen-web-next/src/Switcher.tsx), [src/App.tsx](../apps/margen-web-next/src/App.tsx), [src/markdown.ts](../apps/margen-web-next/src/markdown.ts), [src/Reader.tsx](../apps/margen-web-next/src/Reader.tsx), [src/styles.css](../apps/margen-web-next/src/styles.css).
- **Qué hacer**:
  1. **Snippets de búsqueda a `320×340`**: reducir `lead` cuando el contenedor es angosto/1-línea (p. ej. `lead = 14` bajo `max-width: 420px` o `max-height: 500px`) para que el `<mark>` nunca quede fuera del ellipsis en `320×340`, y limpiar marcadores de lista/encabezado con `trimMarkers`.
  2. **Pluralización en dock**: en [App.tsx:844](../apps/margen-web-next/src/App.tsx#L844), usar `headings.length === 1 ? ' heading' : ' headings'`.
  3. **Properties en móvil (`320px`) y chips de `tags`**: conservar listas YAML como `string[]` en `RenderedNote.properties` ([markdown.ts:34-59](../apps/margen-web-next/src/markdown.ts#L34-L59)) para renderizar `tags` como pills `.tag` (y `aliases` separados), y en `.narrow .properties dd` subir `flex-basis` a `13rem` o apilar valores largos (`> 40` chars) a ancho completo en `320px`.
  4. **Tablas en móvil**: ajustar `.narrow .prose :is(th, td):first-child` de `min-width: 10rem` a `min-width: 7.5rem`, subir visibilidad de `--scroll-shadow` en oscuro (`rgba(0, 0, 0, 0.5)` o borde difuminado cálido) para señalizar scroll lateral.
- **Criterios de aceptación**:
  - En `320×340` buscando `"frontmatter"`, el `<mark>frontmatter</mark>` es visible dentro de cada snippet en pantalla.
  - En `320×568` en `Local LLMs make note-taking private again.md`, la propiedad `angle` usa todo el ancho legible en lugar de comprimirse junto a su clave.
  - En `Welcome.md`, el texto accesible del botón Outline lee `"Outline, 1 heading"`.

---

### 7. Lista de verificación de regresiones tras implementar

Ejecutar sobre build de producción servido bajo **`/margen/`**:
1. `npm --prefix apps/margen-web-next test && npm --prefix apps/margen-web-next run typecheck && npm --prefix apps/margen-web-next run build`.
2. **Arranque limpio (`390×844`)**: verificar `0` peticiones `.wasm`, `0` descarga de `Switcher`/`Appearance`, descarte de `#token=...`, y primera pintura sin FOUC en `system`, `obsidian-light`, `obsidian-dark` y `gruvbox-material-dark-hard`.
3. **Móvil extremo (`320×568`, `390×844`) y teclado (`390×380`, `320×340`)**: `scrollWidth <= innerWidth`, controles `>= 44×44px`, `<mark>` visible en Find, Files/Outline no tapan el dock y devuelven foco al cerrarse.
4. **Navegación e historial**: salto de Outline fija el heading activo y `Back` vuelve a `y=0`; salto desde Backlinks y desde Find (`Text`) aterriza en el bloque correcto y `Back` restaura exactamente el `scrollY` anterior.
5. **Desktop (`1280×800`)**: breadcrumb revela carpeta en Files, `Ctrl+O` / `Ctrl+Shift+F` abren Find, sin rayas decorativas en tab/Files/Outline, contraste AA en los 3 temas.
6. **Seguridad**: verificar con nota sintética de test (sin modificar fixture versionado) que `<u>texto</u>` y `<script>` siguen escapándose como texto literal y ningún Markdown se reescribe.
