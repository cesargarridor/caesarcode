/** Guardadores de las pestañas de tabla abiertas (el visor registra el suyo): `editor.save(path)`
 *  y el diálogo «guardar antes de cerrar» los usan para pestañas que no son de texto. */
export const tabularSavers = new Map<string, () => Promise<void>>();
