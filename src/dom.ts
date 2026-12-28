/** Small helpers over the DOM. */

export function $<T extends HTMLElement = HTMLElement>(id: string): T {
  const element = document.getElementById(id);
  if (!element) throw new Error(`#${id} is missing`);
  return element as T;
}

export function create<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<Omit<HTMLElementTagNameMap[K], "style">> = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const element = Object.assign(document.createElement(tag), props);
  element.append(...children);
  return element;
}

/** A path that wraps between folders rather than inside their names. */
export const wrapping = (path: string) =>
  path.split(/(?<=\\)/).flatMap((part) => [part, document.createElement("wbr")]);

export const showPath = (id: string, path: string) => $(id).replaceChildren(...wrapping(path));

export function showMessage(id: string, text: string | null) {
  $(id).textContent = text ?? "";
  $(id).hidden = !text;
}
