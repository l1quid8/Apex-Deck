/** Options for reading a saved attachment page by page (read_attachment, 3 MB a page). */
export interface AttachmentReadOptions {
  /** Called after each page with the bytes so far and the file's total size. */
  onProgress?(loaded: number, total: number): void;
  /** Called once with the file's size, after the first page. Return false to stop
   *  there; the read then rejects with an AttachmentDeferred that carries the size. */
  confirmSize?(total: number): boolean;
  /** Stops the read between pages. */
  signal?: AbortSignal;
}

/** A read stopped on purpose because the file is bigger than the caller wanted to pull unasked. */
export class AttachmentDeferred extends Error {
  readonly total: number;
  constructor(total: number) { super("This file is large; it was not loaded yet."); this.name = "AttachmentDeferred"; this.total = total; }
}

/** A read the caller gave up on. */
export class AttachmentAborted extends Error {
  constructor() { super("The read was cancelled."); this.name = "AttachmentAborted"; }
}
