<script setup lang="ts">
import { computed } from 'vue'
import { db } from 'atom-file-icons'
import 'atom-file-icons/dist/index.css'

const props = defineProps<{
  name: string
}>()

// The icon database is the file-icons/atom data set (MIT) as a plain JS port.
// `matchName` resolves a file name to its icon; `getClass(0)` yields
// "<icon-class> <light-colour>", which the stylesheet renders as the glyph.
const getClassByName = (name: string): string | null => {
  const icon = db.matchName(name)
  return icon ? icon.getClass(0) : null
}

const className = computed<string[]>(() => {
  let classNames: string | null | undefined = getClassByName(props.name ? props.name : 'mock.md')

  if (!classNames) {
    // Use fallback icon when the icon is unknown.
    classNames = getClassByName('mock.md')
  }
  return (classNames ?? '').split(/\s/)
})
</script>

<template>
  <span
    :class="className"
    class="file-icon"
  />
</template>

<style scoped>
.file-icon {
  flex-shrink: 0;
  margin-right: 5px;
}
</style>
