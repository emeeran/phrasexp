<script lang="ts">
  // PopupAi — AI-action chooser shown over the captured selection (selection-based
  // rewrite): a vertical dropdown menu, scrollable once the builtin set outgrows the
  // popup window. Presentational: navigation keys are handled by the Popup
  // orchestrator, same as search/choose mode. Rows can be dragged to reorder the
  // menu; the new order is persisted by the parent via `onreorder`.
  import Icon from "../common/Icon.svelte";
  import type { AiAction } from "$lib/types";

  let {
    actions,
    selected,
    preview,
    busy,
    onpick,
    onreorder,
  }: {
    actions: AiAction[];
    selected: number;
    preview: string;
    busy: boolean;
    onpick: (a: AiAction) => void;
    onreorder: (ordered: AiAction[]) => void;
  } = $props();

  // Keep the highlighted row visible while arrowing past the scrolled fold.
  let menu: HTMLElement | undefined = $state();
  $effect(() => {
    void selected;
    menu?.querySelector(".action.on")?.scrollIntoView({ block: "nearest" });
  });

  // A drag owns a local copy of the order; otherwise render the parent list.
  // This keeps the live drop position intact until the reorder is committed.
  let dragRows = $state<AiAction[] | null>(null);
  const rows = $derived(dragRows ?? actions);
  let dragIndex = $state<number | null>(null);
  let startY = 0;
  let moved = false;
  // The click that follows a reordering drag must not also run the action.
  let suppressClick = false;

  // Index of the row whose midpoint is below the pointer.
  function indexAt(y: number): number {
    if (!menu) return dragIndex ?? 0;
    const els = Array.from(menu.querySelectorAll<HTMLElement>(".action"));
    for (let i = 0; i < els.length; i++) {
      const r = els[i].getBoundingClientRect();
      if (y < r.top + r.height / 2) return i;
    }
    return Math.max(els.length - 1, 0);
  }

  function startDrag(e: PointerEvent, i: number) {
    if (busy || e.button !== 0) return;
    dragIndex = i;
    dragRows = null;
    startY = e.clientY;
    moved = false;
    suppressClick = false;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function dragMove(e: PointerEvent) {
    if (dragIndex === null) return;
    if (dragRows === null) {
      if (Math.abs(e.clientY - startY) < 4) return;
      dragRows = rows.slice();
    }
    moved = true;
    const to = indexAt(e.clientY);
    if (to === dragIndex) return;
    const next = dragRows.slice();
    const [movedRow] = next.splice(dragIndex, 1);
    next.splice(to, 0, movedRow);
    dragRows = next;
    dragIndex = to;
  }

  function release(e: PointerEvent) {
    const el = e.currentTarget as HTMLElement;
    if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
  }

  function endDrag(e: PointerEvent) {
    const ordered = dragRows;
    release(e);
    dragIndex = null;
    dragRows = null;
    if (ordered && moved) {
      suppressClick = true;
      onreorder(ordered);
    }
  }

  function cancelDrag(e: PointerEvent) {
    release(e);
    dragIndex = null;
    dragRows = null;
  }

  function pick(a: AiAction, e: MouseEvent) {
    if (suppressClick) {
      suppressClick = false;
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    onpick(a);
  }
</script>

<div class="col" style="gap:4px; flex:1; min-height:0">
  <div class="head row between" data-tauri-drag-region>
    <span class="caption" data-tauri-drag-region>AI action on selection</span>
    <span class="preview" data-tauri-drag-region title={preview}>{preview.length > 48 ? `${preview.slice(0, 48)}…` : preview}</span>
  </div>
  <div class="menu" bind:this={menu}>
    {#each rows as a, i (a.id)}
      <button
        class="action"
        class:on={i === selected}
        class:dragging={dragRows !== null && i === dragIndex}
        disabled={busy}
        onclick={(e) => pick(a, e)}
        onpointerdown={(e) => startDrag(e, i)}
        onpointermove={dragMove}
        onpointerup={endDrag}
        onpointercancel={cancelDrag}
      >
        <span class="grip" aria-hidden="true">⠿</span>
        <Icon name="ai" size={13} />
        <span class="label">{a.name}</span>
        {#if i < 9}<span class="key">{i + 1}</span>{/if}
      </button>
    {/each}
  </div>
  {#if busy}
    <div class="caption" style="padding:4px 8px">Working…</div>
  {/if}
</div>

<style>
  .head {
    padding: 2px 8px 4px;
    border-bottom: 1px solid var(--border-soft);
    cursor: grab;
    user-select: none;
  }
  .head:active {
    cursor: grabbing;
  }
  .preview {
    font-size: var(--fs-xs);
    color: var(--text-faint);
    max-width: 50%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .menu {
    flex: 1;
    min-height: 0;
    max-height: 380px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 2px;
  }
  .action {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    border-radius: var(--radius-xs);
    padding: 6px 8px;
    font-size: var(--fs-base);
    color: var(--text);
    cursor: grab;
    user-select: none;
    touch-action: none;
  }
  .action:hover:not(:disabled),
  .action:focus-visible,
  .action.on {
    background: var(--accent-soft);
    color: var(--accent);
    outline: none;
  }
  .action.dragging {
    opacity: 0.85;
    box-shadow: 0 0 0 1px var(--accent);
  }
  .action:disabled {
    opacity: 0.5;
    cursor: wait;
  }
  .grip {
    font-size: var(--fs-xs);
    line-height: 1;
    letter-spacing: -1px;
    color: var(--text-faint);
  }
  .label {
    flex: 1;
  }
  .key {
    font-size: var(--fs-xs);
    color: var(--text-faint);
    border: 1px solid var(--border);
    border-radius: var(--radius-xs);
    padding: 0 5px;
  }
</style>
