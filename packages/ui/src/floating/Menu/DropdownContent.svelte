<script lang="ts">
  import type { Snippet } from 'svelte';
  import { DropdownMenu } from 'bits-ui';
  import '../menu.css';
  import { pop } from '../../motion';

  /** `end` for a trigger at the trailing edge of a row, so the menu opens
   *  toward the content instead of off the side of its container. */
  let { children, align = 'start' }: { children: Snippet; align?: 'start' | 'center' | 'end' } = $props();
</script>

<DropdownMenu.Portal>
  <DropdownMenu.Content forceMount sideOffset={6} {align} collisionPadding={8}>
    {#snippet child({ props, wrapperProps, open })}
      {#if open}
        <div {...wrapperProps}>
          <div {...props} class="st-menu" transition:pop>
            {@render children()}
          </div>
        </div>
      {/if}
    {/snippet}
  </DropdownMenu.Content>
</DropdownMenu.Portal>
