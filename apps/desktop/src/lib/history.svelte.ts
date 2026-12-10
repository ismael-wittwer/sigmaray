interface Entry {
  snap: string;
  label: string;
}

const LIMIT = 200;

/** Snapshot undo/redo: every commit stores the document as it was before the change. */
export class History {
  private past: Entry[] = [];
  private future: Entry[] = [];
  private current: string | null = null;
  canUndo = $state(false);
  canRedo = $state(false);
  undoLabel = $state("");
  redoLabel = $state("");

  reset(snap: string) {
    this.past = [];
    this.future = [];
    this.current = snap;
    this.sync();
  }

  commit(snap: string, label: string) {
    if (snap === this.current) return;
    if (this.current !== null) this.past.push({ snap: this.current, label });
    if (this.past.length > LIMIT) this.past.shift();
    this.current = snap;
    this.future = [];
    this.sync();
  }

  undo(): Entry | null {
    const p = this.past.pop();
    if (!p || this.current === null) return null;
    this.future.push({ snap: this.current, label: p.label });
    this.current = p.snap;
    this.sync();
    return p;
  }

  redo(): Entry | null {
    const f = this.future.pop();
    if (!f || this.current === null) return null;
    this.past.push({ snap: this.current, label: f.label });
    this.current = f.snap;
    this.sync();
    return f;
  }

  private sync() {
    this.canUndo = this.past.length > 0;
    this.canRedo = this.future.length > 0;
    this.undoLabel = this.past.at(-1)?.label ?? "";
    this.redoLabel = this.future.at(-1)?.label ?? "";
  }
}
