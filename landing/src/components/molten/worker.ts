import { Painter, type Look } from "./painter";

export type Message =
  | { do: "start"; still: boolean }
  | { do: "add"; id: number; look: Look; canvas?: OffscreenCanvas }
  | { do: "change"; id: number; look: Partial<Look> }
  | { do: "remove"; id: number };

let painter: Painter;
// A canvas can only be handed over once, so it stays here in case its place on the page comes back.
const canvases = new Map<number, OffscreenCanvas>();

addEventListener("message", ({ data }: MessageEvent<Message>) => {
  if (data.do === "start") painter = new Painter(new OffscreenCanvas(300, 150), data.still);
  else if (data.do === "add") {
    if (data.canvas) canvases.set(data.id, data.canvas);
    painter.add(data.id, canvases.get(data.id)!, data.look);
  } else if (data.do === "change") painter.change(data.id, data.look);
  else painter.remove(data.id);
});
