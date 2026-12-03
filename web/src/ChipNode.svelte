<script lang="ts">
  import { Handle, Position, type NodeProps } from "@xyflow/svelte";

  let { data }: NodeProps & { data: { hidden: number } } = $props();
</script>

<div class="chip" title="Click to show unchanged declarations in this file">
  <Handle type="target" position={Position.Left} isConnectable={false} />
  +{data.hidden} unchanged
  <Handle type="source" position={Position.Right} isConnectable={false} />
</div>
