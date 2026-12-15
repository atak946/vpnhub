/** Telefon fotoğrafları büyük olur; jsQR farklı boylarda farklı sonuç verebilir */
const SIZES = [1600, 1000, 600];

/** Görseldeki QR'ın metnini döner (yoksa null). Yerelde çözülür, görsel hiçbir yere gönderilmez. */
export async function readQr(file: File): Promise<string | null> {
  const { default: jsQR } = await import("jsqr");
  const image = await createImageBitmap(file);
  try {
    for (const size of SIZES) {
      const scale = Math.min(1, size / Math.max(image.width, image.height));
      const width = Math.max(1, Math.round(image.width * scale));
      const height = Math.max(1, Math.round(image.height * scale));
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      const ctx = canvas.getContext("2d");
      if (!ctx) return null;
      ctx.drawImage(image, 0, 0, width, height);
      const hit = jsQR(ctx.getImageData(0, 0, width, height).data, width, height);
      if (hit?.data) return hit.data;
    }
    return null;
  } finally {
    image.close();
  }
}
