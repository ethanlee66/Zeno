/** A file dropped outside a drop zone would make the browser leave the page and open the file. Drop zones handle their
 *  events below `window` and call `preventDefault`, so only drags nobody wants get here. */
export function guardStrayDrops(): void {
  const refuse = (e: DragEvent) => {
    if (e.defaultPrevented || !e.dataTransfer?.types.includes("Files")) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "none";
  };
  window.addEventListener("dragover", refuse);
  window.addEventListener("drop", refuse);
}
