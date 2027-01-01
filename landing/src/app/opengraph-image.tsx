import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { ImageResponse } from "next/og";
import sharp from "sharp";
import { Lockup } from "@/components/brand";
import { HEADLINE, TITLE } from "@/lib/site";

export const alt = TITLE;
export const size = { width: 1200, height: 630 };
export const contentType = "image/jpeg";

/** The words in lines of about the same length, which the renderer does not do by itself. */
function lines(text: string, length: number) {
  const out = [""];
  for (const word of text.split(" ")) {
    const line = `${out.at(-1)} ${word}`.trim();
    if (line.length > length) out.push(word);
    else out[out.length - 1] = line;
  }
  return out;
}

/** What people see when somebody shares the page. The slices are a picture of the shader, the words are always current. */
export default async function Image() {
  // The renderer forgets about kerning when it measures a word, which makes the spaces uneven. So the font has none.
  const [font, slices] = await Promise.all([
    readFile(join(process.cwd(), "src/assets/Geist-SemiBold-NoKerning.ttf")),
    readFile(join(process.cwd(), "src/assets/share-slices.jpg"), "base64"),
  ]);
  const picture = new ImageResponse(
    (
      <div style={{ width: "100%", height: "100%", display: "flex", justifyContent: "space-between", padding: 24, background: "#fffaf0", color: "#4a1a7c" }}>
        <div style={{ display: "flex", flexDirection: "column", justifyContent: "space-between", width: 620, padding: "12px 0 16px 12px" }}>
          <Lockup width={232} height={40} />
          <div style={{ display: "flex", flexDirection: "column", fontFamily: "Geist", fontSize: 74, lineHeight: 1, letterSpacing: -3 }}>
            {lines(`${HEADLINE}.`, 18).map((line) => (
              <div key={line}>{line}</div>
            ))}
          </div>
        </div>
        {/* eslint-disable-next-line @next/next/no-img-element */}
        <img src={`data:image/jpeg;base64,${slices}`} width={514} height={582} alt="" />
      </div>
    ),
    { ...size, fonts: [{ name: "Geist", data: font, weight: 600, style: "normal" }] },
  );
  // The grain makes a PNG too heavy for some messengers.
  const jpeg = await sharp(await picture.arrayBuffer()).jpeg({ quality: 88, chromaSubsampling: "4:4:4", mozjpeg: true }).toBuffer();
  return new Response(new Uint8Array(jpeg), { headers: { "Content-Type": contentType } });
}
