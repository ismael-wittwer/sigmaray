<script lang="ts" module>
  const PATHS: Record<string, string> = {
    open: "M2.5 4.5h4l1.5 1.5h5.5v6.5h-11z",
    export: "M8 2.5v8M4.5 6 8 2.5 11.5 6M3 10.5v3h10v-3",
    undo: "M5.5 4 2.5 7l3 3M2.5 7h7a3.5 3.5 0 0 1 0 7H7",
    redo: "M10.5 4l3 3-3 3M13.5 7h-7a3.5 3.5 0 0 0 0 7H9",
    search: "M7 12a5 5 0 1 0 0-10 5 5 0 0 0 0 10zM10.8 10.8l3 3",
    sun: "M8 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM8 1v1.5M8 13.5V15M1 8h1.5M13.5 8H15M3 3l1 1M12 12l1 1M3 13l1-1M12 4l1-1",
    moon: "M13 9.5A5.5 5.5 0 1 1 6.5 3a4.5 4.5 0 0 0 6.5 6.5z",
    x: "M4 4l8 8M12 4l-8 8",
    check: "M3 8.5l3 3 7-7",
    chevron: "M6 4l4 4-4 4",
    down: "M4 6l4 4 4-4",
    copy: "M5.5 5.5h7v7h-7zM3.5 10.5v-7h7",
    folder: "M2.5 4.5h4l1.5 1.5h5.5v6.5h-11z",
    reset: "M3 8a5 5 0 1 0 1.5-3.5M3 2.5v2.5h2.5",
    play: "M5 3.5v9l7.5-4.5z",
    stop: "M4.5 4.5h7v7h-7z",
    trash: "M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.5 9h6l.5-9",
    key: "M10 9a3.5 3.5 0 1 0-3.4-2.6L2.5 10.5V13h2.5v-1.5h1.5V10h1.4l.4-.4A3.5 3.5 0 0 0 10 9z",
    download: "M8 2.5v8M4.5 7 8 10.5 11.5 7M3 13.5h10",
    pin: "M9.5 2.5l4 4-2 1-2.5 2.5.5 3-1.5 1.5L3.5 10l1.5-1.5 3 .5L10.5 6.5l1-2z M3.5 12.5l2-2",
    warning: "M8 2.5l6 11H2zM8 6.5v3.5M8 11.8v.2",
    info: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 7.5V11M8 5v.2",
    sparkle: "M8 2l1.3 3.7L13 7l-3.7 1.3L8 12l-1.3-3.7L3 7l3.7-1.3zM12.5 11.5l.5 1.5 1.5.5-1.5.5-.5 1.5-.5-1.5-1.5-.5 1.5-.5z",
    cloud: "M4.5 12.5a3 3 0 0 1-.4-6 4 4 0 0 1 7.7 1A2.5 2.5 0 0 1 11.5 12.5z",
    layers: "M8 2.5l6 3-6 3-6-3zM2 8.5l6 3 6-3M2 11l6 3 6-3",
    cube: "M8 1.5l5.5 3v7L8 14.5l-5.5-3v-7zM2.5 4.5 8 7.5l5.5-3M8 7.5v7",
    grid: "M2.5 2.5h11v11h-11zM6.2 2.5v11M9.8 2.5v11M2.5 6.2h11M2.5 9.8h11",
    compare: "M8 1.5v13M2.5 3.5h11v9h-11z",
    image: "M2.5 3h11v10h-11zM2.5 10.5l3-3 3 3 2-2 3 3M10.5 6.2v.1",
    mesh: "M8 2l5.2 3v6L8 14l-5.2-3V5zM2.8 5L8 8l5.2-3M8 8v6M2.8 11L8 8l5.2 3M8 2v6",
    chip: "M4.5 4.5h7v7h-7zM6.5 2v2.5M9.5 2v2.5M6.5 11.5V14M9.5 11.5V14M2 6.5h2.5M2 9.5h2.5M11.5 6.5H14M11.5 9.5H14",
    plus: "M8 3v10M3 8h10",
    edit: "M10.5 2.5l3 3L6 13H3v-3zM9 4l3 3",
    dot: "M8 9.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3z",
    log: "M3 4h10M3 8h10M3 12h6",
    target: "M8 13.5a5.5 5.5 0 1 0 0-11 5.5 5.5 0 0 0 0 11zM8 10a2 2 0 1 0 0-4 2 2 0 0 0 0 4z",
    crop: "M4.5 1.5v10h10M1.5 4.5h10v10",
    pipette: "M11 2.5l2.5 2.5-1.8 1.8-2.5-2.5zM9.2 4.3l2.5 2.5L5.5 13H3v-2.5z",
    globe: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM2 8h12M8 2c-2.2 2-2.2 10 0 12M8 2c2.2 2 2.2 10 0 12",
    bandage: "M3.2 9.8l6.6-6.6a2.1 2.1 0 0 1 3 3l-6.6 6.6a2.1 2.1 0 0 1-3-3zM6.5 6.5l3 3",
  };
</script>

<script lang="ts">
  let { name, size = 16 }: { name: string; size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d={PATHS[name] ?? PATHS.dot} />
</svg>
