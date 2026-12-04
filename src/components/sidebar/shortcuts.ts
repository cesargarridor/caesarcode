const mac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
const mod = mac ? '⌘' : 'Ctrl+';

/** Atajos del árbol mostrados en el menú contextual. */
export const SHORTCUT = {
  copy: `${mod}C`,
  cut: `${mod}X`,
  paste: `${mod}V`,
  move: 'F6',
};
