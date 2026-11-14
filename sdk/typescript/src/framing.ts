/** Content-Length framing parser and serializer for stdio JSON-RPC transport (Appendix B.2, PLG-21). */

export class FrameParser {
  private buffer: Buffer = Buffer.alloc(0);

  public append(chunk: Buffer): void {
    this.buffer = Buffer.concat([this.buffer, chunk]);
  }

  public nextMessage(): unknown | null {
    const headerEnd = this.buffer.indexOf("\r\n\r\n");
    if (headerEnd === -1) {
      return null;
    }

    const headerText = this.buffer.subarray(0, headerEnd).toString("ascii");
    let contentLength: number | null = null;

    for (const line of headerText.split("\r\n")) {
      const idx = line.indexOf(":");
      if (idx !== -1) {
        const name = line.substring(0, idx).trim().toLowerCase();
        if (name === "content-length") {
          contentLength = parseInt(line.substring(idx + 1).trim(), 10);
        }
      }
    }

    if (contentLength === null || isNaN(contentLength)) {
      // Discard invalid header and continue
      this.buffer = this.buffer.subarray(headerEnd + 4);
      return null;
    }

    const bodyStart = headerEnd + 4;
    const totalMsgLen = bodyStart + contentLength;

    if (this.buffer.length < totalMsgLen) {
      // Need more data
      return null;
    }

    const bodyBuffer = this.buffer.subarray(bodyStart, totalMsgLen);
    this.buffer = this.buffer.subarray(totalMsgLen);

    try {
      return JSON.parse(bodyBuffer.toString("utf8"));
    } catch {
      return null;
    }
  }
}

export function encodeMessage(msg: unknown): Buffer {
  const json = Buffer.from(JSON.stringify(msg), "utf8");
  const header = Buffer.from(`Content-Length: ${json.length}\r\n\r\n`, "ascii");
  return Buffer.concat([header, json]);
}
