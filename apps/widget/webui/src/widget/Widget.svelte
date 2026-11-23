<script lang="ts">
  import { tick } from 'svelte';
  import { fade } from 'svelte/transition';
  import { AudioLines, Check, EyeOff, History, Mic, Settings, X } from '@lucide/svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { Button, DropdownMenu, Halo, MicGlyph, Keycap, LayerRoot, MenuItem, MenuSeparator, Popover, Spinner, StatusDot, Tooltip, formatShortcut } from '@speaktype/ui';
  import MicPicker from '../lib/app/MicPicker.svelte';
  import ModelMenu from '../lib/app/ModelMenu.svelte';
  import { liveQuery, useEvent } from '../lib/data';
  import {
    commands,
    getOnboardingStatus,
    getSettings,
    hideWidget,
    openOnboarding,
    openSettings,
    saveWindowPosition,
    toggleRecording,
    cancelRecording,
  } from '../lib/ipc';
  import { useDictation, type Action, type View } from './dictation.svelte';
  import { duration, reducedMotion } from '@speaktype/ui/motion';
  import Recording from './Recording.svelte';
  import SessionBar from './SessionBar.svelte';
  import { useSession, type Saved } from './session.svelte';
  import { EDGE_INSET, createLayout, sameRegions, type Box, type Extent } from './windowFit';
  import { defaultDictationShortcut } from '../lib/format';

  const SIZES = { regular: 40, large: 50 } as const;
  const DRAG_PX = 5;
  const READY_MS = 3000;
  const CARD_MS = 10_000;
  const LOCATE_MS = 2500;

  const settings = liveQuery('settings', getSettings, { invalidateOn: ['settings-changed'] });
  const status = liveQuery('onboarding-status', getOnboardingStatus, {
    invalidateOn: ['sidecar:permissions', 'onboarding:opened', 'onboarding:finished', 'settings-changed'],
  });
  const dictation = useDictation();

  const size = $derived(SIZES[settings.data?.widget_size as keyof typeof SIZES] ?? SIZES.regular);
  const session = useSession();
  // A Show & Tell session takes the pill over; dictation's key mutes it meanwhile.
  type WidgetView = View | { kind: 'session' } | ({ kind: 'saved' } & Saved);
  const view = $derived<WidgetView>(
    session.active ? { kind: 'session' } : session.saved ? { kind: 'saved', ...session.saved } : dictation.view,
  );
  const unfinished = $derived(!!status.data && !(status.data.microphone && status.data.accessibility && status.data.model));
  const halo = $derived.by(() => {
    switch (view.kind) {
      case 'recording':
        return 'recording';
      case 'session':
        return session.muted ? null : 'recording';
      case 'preparing':
        return 'active';
      case 'pasted':
        return 'success';
      case 'notice':
        return 'tone' in view ? view.tone : view.halo;
      default:
        return null;
    }
  });

  let stage = $state<HTMLElement>();
  let face = $state<HTMLElement>();
  let cardEl = $state<HTMLElement>();
  let menuOpen = $state(false);
  let panel = $state<'mic' | 'model' | null>(null);

  let server = $state<{ tone: 'accent' | 'danger' | 'success'; label: string } | null>(null);
  let serverTimer: ReturnType<typeof setTimeout> | undefined;
  let card = $state<string | null>(null);
  let cardTimer: ReturnType<typeof setTimeout> | undefined;
  let locating = $state(false);
  let locateTimer: ReturnType<typeof setTimeout> | undefined;

  const dot = $derived(server ?? (unfinished ? { tone: 'warning' as const, label: 'Finish setup' } : null));

  useEvent('server:starting', () => {
    clearTimeout(serverTimer);
    server = { tone: 'accent', label: 'Server starting…' };
  });
  useEvent<{ reason?: string }>('server:error', ({ reason }) => {
    clearTimeout(serverTimer);
    server = { tone: 'danger', label: `Server error: ${reason ?? 'unknown'}` };
  });
  useEvent('server:ready', () => {
    clearTimeout(serverTimer);
    server = { tone: 'success', label: 'Server ready' };
    serverTimer = setTimeout(() => (server = null), READY_MS);
  });
  useEvent<{ hotkey: string }>('onboarding:finished', ({ hotkey }) => {
    card = `Click the mic or press ${formatShortcut(hotkey.split('+')).join('')}`;
    clearTimeout(cardTimer);
    cardTimer = setTimeout(() => (card = null), CARD_MS);
  });
  // A drag ended near an edge: the window hangs past the screen until it's laid out again.
  useEvent('widget:relayout', () => layout(target, true));
  useEvent<{ duration_ms?: number }>('widget:highlight', ({ duration_ms }) => {
    locating = true;
    clearTimeout(locateTimer);
    locateTimer = setTimeout(() => (locating = false), duration_ms ?? LOCATE_MS);
  });
  $effect(() => () => {
    clearTimeout(serverTimer);
    clearTimeout(cardTimer);
    clearTimeout(locateTimer);
  });
  $effect(() => {
    if (view.kind === 'recording') card = null;
  });

  const CARD_GAP = 12;
  const round = $derived(view.kind === 'idle' || view.kind === 'pasted');
  let faceSize = $state<Extent>({ width: 0, height: 0 });
  let cardSize = $state<Extent>({ width: 0, height: 0 });
  let pill = $state<Box | null>(null);
  let morphing = $state(false);

  /** An element's laid-out size, kept current. */
  function observeSize(el: HTMLElement | undefined, set: (size: Extent) => void) {
    if (!el) return set({ width: 0, height: 0 });
    const read = () => set({ width: el.offsetWidth, height: el.offsetHeight });
    const observer = new ResizeObserver(read);
    observer.observe(el);
    read();
    return () => observer.disconnect();
  }
  $effect(() => observeSize(face, (size) => (faceSize = size)));
  $effect(() => observeSize(cardEl ?? undefined, (size) => (cardSize = size)));

  const target = $derived({ size: faceSize, inset: round ? 0 : EDGE_INSET });

  /** Draws the pill at `next`; after the first placement, CSS morphs it there. */
  function show(next: Box) {
    morphing = pill !== null && !reducedMotion.current;
    pill = next;
  }

  const layout = createLayout(show);
  $effect(() => {
    void target;
    void tick().then(() => layout(target));
  });

  // Clicks pass through the transparent stage except here: the pill and the card, or the whole
  // window while a menu is open so a click outside it closes it.
  let regions: Box[] = [];
  $effect(() => {
    const next: Box[] = [];
    if (menuOpen || panel !== null) next.push({ x: 0, y: 0, width: windowWidth, height: windowHeight });
    else {
      if (pill) next.push(pill);
      void cardLeft;
      if (cardEl && cardSize.width) {
        const r = cardEl.getBoundingClientRect();
        next.push({ x: r.x, y: r.y, width: r.width, height: r.height });
      }
    }
    if (sameRegions(regions, next)) return;
    regions = next;
    commands.setWidgetHitRegions(next).catch(report);
  });

  let windowWidth = $state(0);
  let windowHeight = $state(0);
  const cardAbove = $derived(!pill || pill.y >= cardSize.height + CARD_GAP);
  const cardLeft = $derived.by(() => {
    const half = cardSize.width / 2;
    const centre = pill ? pill.x + pill.width / 2 : windowWidth / 2;
    return Math.min(Math.max(centre, half), Math.max(half, windowWidth - half));
  });

  let press: { x: number; y: number } | undefined;
  let dragged = false;

  function endPress() {
    press = undefined;
    window.removeEventListener('pointermove', onPointerMove);
    window.removeEventListener('pointerup', endPress);
  }

  function onPointerMove(event: PointerEvent) {
    if (!press || Math.hypot(event.screenX - press.x, event.screenY - press.y) < DRAG_PX) return;
    dragged = true;
    endPress();
    getCurrentWindow()
      .startDragging()
      .then(() => layout(target, true))
      .then(() => saveWindowPosition())
      .catch((error) => console.error('[widget] drag failed', error));
  }

  function onPointerDown(event: PointerEvent) {
    if (event.button !== 0 || view.kind === 'recording' || view.kind === 'transcribing') return;
    if ((event.target as Element).closest('[data-action]')) return;
    dragged = false;
    press = { x: event.screenX, y: event.screenY };
    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', endPress);
  }

  function onContextMenu(event: MouseEvent) {
    event.preventDefault();
    menuOpen = true;
  }

  const report = (error: unknown) => console.error('[widget]', error);

  let copied = $state(false);
  function copySession(id: number) {
    session
      .copy(id)
      .then(() => (copied = true))
      .catch(report);
  }
  $effect(() => {
    if (view.kind !== 'saved') copied = false;
  });

  function mic() {
    if (dragged) return;
    (unfinished ? openOnboarding() : toggleRecording(false)).catch(report);
  }

  const actions: Record<Action, { label: string; run: () => void }> = {
    pasteAgain: {
      label: 'Paste again',
      run: () => {
        commands.pasteLast().catch(report);
        dictation.dismiss();
      },
    },
    tryAgain: { label: 'Try again', run: () => toggleRecording(false).catch(report) },
    chooseMic: { label: 'Choose mic', run: () => (panel = 'mic') },
  };
</script>

<svelte:window bind:innerWidth={windowWidth} bind:innerHeight={windowHeight} />

<LayerRoot>
  <div class="widget" style:--size="{size}px" style:--k={size / 40}>
    {#if card !== null}
      <div
        class="card"
        bind:this={cardEl}
        style:left="{cardLeft}px"
        style:top={pill ? `${cardAbove ? pill.y - CARD_GAP : pill.y + pill.height + CARD_GAP}px` : undefined}
        class:above={cardAbove}
      >
        <div class="card-text">
          <p class="card-title">You're all set</p>
          <p class="card-hint">{card}</p>
        </div>
        <button type="button" class="card-close" aria-label="Dismiss" onclick={() => (card = null)}>
          <X size={12} strokeWidth={2.2} aria-hidden="true" />
        </button>
      </div>
    {/if}

    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="stage"
      class:locating
      class:morphing
      class:placed={pill !== null}
      bind:this={stage}
      style:left={pill ? `${pill.x}px` : undefined}
      style:top={pill ? `${pill.y}px` : undefined}
      style:width="{pill?.width ?? faceSize.width}px"
      style:height="{pill?.height ?? faceSize.height}px"
      onpointerdown={onPointerDown}
      oncontextmenu={onContextMenu}
    >
      <Halo tone={halo}>
        <div class="pill" class:haloed={halo !== null}>
          {#key view.kind}
            <div class="face {view.kind}" class:round bind:this={face} in:fade={{ duration: duration.fast }}>
              {#if view.kind === 'idle'}
                <Tooltip label="Dictate" shortcut={(settings.data?.shortcuts?.dictation ?? defaultDictationShortcut()).split('+')}>
                  {#snippet children(tooltipProps)}
                    <button type="button" {...tooltipProps} class="mic" aria-label="Dictate" onclick={mic}>
                      <MicGlyph size={Math.round(size / 2)} />
                    </button>
                  {/snippet}
                </Tooltip>
              {:else if view.kind === 'session'}
                <SessionBar {session} />
              {:else if view.kind === 'saved'}
                {@const marks = view.marks}
                <span class="text">Session saved{marks ? ` · ${marks} ${marks === 1 ? 'mark' : 'marks'}` : ''}</span>
                <Button size={28} class="pill-action" data-action onclick={() => copySession(view.sessionId)}>{copied ? 'Copied' : 'Copy'}</Button>
              {:else if view.kind === 'recording'}
                <Recording onstop={() => toggleRecording(true).catch(report)} oncancel={() => cancelRecording().catch(report)} />
              {:else if view.kind === 'transcribing'}
                <span class="dots" role="status" aria-label="Transcribing"><i></i><i></i><i></i></span>
              {:else if view.kind === 'preparing'}
                <span class="spinner"><Spinner /></span>
                <span class="text">Getting ready…</span>
              {:else if view.kind === 'pasted'}
                <Check size={18} strokeWidth={2.2} color="var(--st-success)" role="img" aria-label="Pasted" />
              {:else}
                {#if view.dot}<span class="amber"></span>{/if}
                {#if view.copiedKeys}
                  <span class="text">Copied. Press <Keycap key="⌘" /><Keycap key="V" /> to paste</span>
                {:else}
                  <span class="text">{view.message}</span>
                {/if}
                {#if view.action}
                  {@const action = actions[view.action]}
                  <Button size={28} class="pill-action" data-action onclick={action.run}>{action.label}</Button>
                {/if}
              {/if}
            </div>
          {/key}
        </div>
      </Halo>
      {#if session.caption && view.kind === 'session'}
        <p class="caption" aria-live="polite">{session.caption}</p>
      {/if}
      {#if dot && view.kind === 'idle'}
        <span class="dot"><StatusDot tone={dot.tone} label={dot.label} /></span>
      {/if}

      <DropdownMenu.Root bind:open={menuOpen}>
        <DropdownMenu.Trigger>
          {#snippet child({ props })}<span {...props} class="anchor" aria-hidden="true"></span>{/snippet}
        </DropdownMenu.Trigger>
        <DropdownMenu.Content>
          <MenuItem label="Microphone" onSelect={() => (panel = 'mic')}>
            {#snippet icon()}<Mic size={15} strokeWidth={1.8} aria-hidden="true" />{/snippet}
          </MenuItem>
          <MenuItem label="Speech model" onSelect={() => (panel = 'model')}>
            {#snippet icon()}<AudioLines size={15} strokeWidth={1.8} aria-hidden="true" />{/snippet}
          </MenuItem>
          <MenuSeparator />
          <MenuItem label="History" onSelect={() => commands.openSettings('history').catch(report)}>
            {#snippet icon()}<History size={15} strokeWidth={1.8} aria-hidden="true" />{/snippet}
          </MenuItem>
          <MenuItem label="Settings" onSelect={() => openSettings().catch(report)}>
            {#snippet icon()}<Settings size={15} strokeWidth={1.8} aria-hidden="true" />{/snippet}
          </MenuItem>
          <MenuSeparator />
          <MenuItem label="Hide widget" onSelect={() => hideWidget().catch(report)}>
            {#snippet icon()}<EyeOff size={15} strokeWidth={1.8} aria-hidden="true" />{/snippet}
          </MenuItem>
        </DropdownMenu.Content>
      </DropdownMenu.Root>

      <Popover bind:open={() => panel !== null, (open) => !open && (panel = null)}>
        {#snippet trigger(props)}<span {...props} class="anchor" aria-hidden="true"></span>{/snippet}
        <div class="popover-body">
          {#if panel === 'mic'}
            <MicPicker />
          {:else if panel === 'model'}
            <ModelMenu trigger="row" onopenproviders={() => commands.openSettings('providers').catch(report)} />
          {/if}
        </div>
      </Popover>
    </div>
  </div>
</LayerRoot>

<style>
  :global(html),
  :global(body) {
    /* The pill is placed in exact window coordinates; a default body margin shifts it. */
    margin: 0;
    overflow: hidden;
    background: transparent;
    user-select: none;
    -webkit-user-select: none;
  }

  .widget {
    position: relative;
    width: 100vw;
    height: 100vh;
    overflow: hidden;
    color: rgba(255, 255, 255, 0.88);
    font-family: var(--st-font-family);
    font-size: 12px;
  }
  /* Placed by the layout in window coordinates; until then, centred in the starting square. */
  .stage {
    position: absolute;
    left: 50%;
    top: 50%;
    translate: -50% -50%;
    display: flex;
  }
  .stage.placed {
    translate: none;
  }
  .stage.morphing {
    transition-property: left, top, width, height;
    transition-duration: var(--st-dur-morph);
    transition-timing-function: var(--st-ease-morph);
  }
  .stage > :global(.halo) {
    width: 100%;
    height: 100%;
  }
  .anchor {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .stage.locating::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: 999px;
    box-shadow: 0 0 0 1.5px var(--st-accent);
    animation: locate 0.9s var(--st-ease-out) 3;
    pointer-events: none;
  }
  @keyframes locate {
    from {
      opacity: 1;
      transform: scale(1);
    }
    to {
      opacity: 0;
      transform: scale(1.5);
    }
  }

  /* The pill clips its face, so content appears as the pill grows around it. */
  .pill {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
    border-radius: 999px;
    background: rgba(40, 40, 42, 0.96);
    box-shadow:
      0 0 0 0.5px rgba(255, 255, 255, 0.14),
      0 0 0 1px rgba(0, 0, 0, 0.25),
      0 6px 18px rgba(0, 0, 0, 0.25);
  }
  .pill.haloed {
    box-shadow: none;
  }
  .face {
    position: absolute;
    left: 50%;
    top: 50%;
    translate: -50% -50%;
    display: flex;
    align-items: center;
    gap: calc(10px * var(--k));
    box-sizing: border-box;
    width: max-content;
    height: var(--size);
    padding: 0 calc(16px * var(--k));
    white-space: nowrap;
  }
  .face.round {
    justify-content: center;
    width: calc(44px * var(--k));
    height: calc(44px * var(--k));
    padding: 0;
  }
  .face.recording {
    padding: 0 calc(7px * var(--k)) 0 calc(8px * var(--k));
  }
  .face.preparing {
    gap: calc(8px * var(--k));
  }
  .face.notice {
    gap: calc(8px * var(--k));
    padding: 0 calc(16px * var(--k));
  }
  .face.notice:has(:global(.pill-action)) {
    gap: calc(10px * var(--k));
    padding: 0 calc(7px * var(--k)) 0 calc(14px * var(--k));
  }
  .face.session {
    gap: calc(8px * var(--k));
    padding: 0 calc(7px * var(--k)) 0 calc(14px * var(--k));
  }
  .face.saved {
    gap: calc(10px * var(--k));
    padding: 0 calc(7px * var(--k)) 0 calc(14px * var(--k));
  }
  .caption {
    position: absolute;
    top: calc(100% + 8px);
    left: 50%;
    width: max-content;
    max-width: 360px;
    margin: 0;
    padding: 6px 10px;
    border-radius: 10px;
    background: rgba(28, 28, 30, 0.88);
    color: rgba(255, 255, 255, 0.9);
    font-size: 12px;
    line-height: 1.35;
    text-align: center;
    translate: -50% 0;
    pointer-events: none;
  }
  .face.transcribing {
    gap: calc(6px * var(--k));
    padding: 0 calc(18px * var(--k));
  }

  .mic {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: #fff;
  }
  .mic:focus-visible {
    outline: none;
    box-shadow: var(--st-focus-ring);
  }
  .dot {
    position: absolute;
    top: 0;
    right: 0;
    display: flex;
    padding: 2px;
    border-radius: 50%;
    background: rgba(40, 40, 42, 1);
  }

  .text {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: rgba(255, 255, 255, 0.88);
    --keycap-size: 18px;
  }
  .spinner {
    display: flex;
    color: #64b5ff;
  }
  .amber {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--st-warning);
  }
  .face :global(.pill-action) {
    height: calc(26px * var(--k));
    padding: 0 10px;
    border-radius: 999px;
    font-size: 12px;
    color: rgba(255, 255, 255, 0.9);
  }

  .dots {
    display: inline-flex;
    gap: calc(6px * var(--k));
  }
  .dots i {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #fff;
    animation: pulse 1.2s ease-in-out infinite;
  }
  .dots i:nth-child(2) {
    animation-delay: 0.2s;
  }
  .dots i:nth-child(3) {
    animation-delay: 0.4s;
  }
  @keyframes pulse {
    0%,
    100% {
      opacity: 0.25;
    }
    40% {
      opacity: 1;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .dots i {
      animation: none;
    }
    .dots i:nth-child(2) {
      opacity: 0.55;
    }
    .dots i:nth-child(3) {
      opacity: 0.25;
    }
  }

  .card {
    position: absolute;
    translate: -50% 0;
    display: flex;
    align-items: center;
    gap: 10px;
    box-sizing: border-box;
    padding: 8px 8px 8px 14px;
    border-radius: 14px;
    background: rgba(40, 40, 42, 0.96);
    box-shadow:
      0 0 0 0.5px rgba(255, 255, 255, 0.14),
      0 0 0 1px rgba(0, 0, 0, 0.25),
      0 6px 18px rgba(0, 0, 0, 0.25);
  }
  .card.above {
    translate: -50% -100%;
  }
  .card-text p {
    margin: 0;
  }
  .card-title {
    font-size: 13px;
    font-weight: 600;
  }
  .card-hint {
    margin-top: 2px !important;
    color: rgba(255, 255, 255, 0.6);
    font-size: 12px;
  }
  .card-close {
    display: grid;
    flex: none;
    place-items: center;
    align-self: flex-start;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: rgba(255, 255, 255, 0.55);
  }
  .card-close:hover {
    background: var(--st-fill);
    color: #fff;
  }
  .card-close:focus-visible {
    outline: none;
    box-shadow: var(--st-focus-ring);
  }

  .popover-body {
    width: 300px;
  }
</style>
