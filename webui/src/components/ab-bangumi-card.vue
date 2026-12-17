<script lang="ts" setup>
import { Write } from '@icon-park/vue-next';
import type { BangumiRule } from '#/bangumi';

defineProps<{
  bangumi: BangumiRule;
}>();

defineEmits(['click']);
</script>

<template>
  <div w="full pc:150" is-btn @click="() => $emit('click')">
    <div rounded-4 overflow-hidden poster-shandow rel>
      <ab-image
        :src="bangumi.poster_link"
        :aspect-ratio="1 / 1.5"
        w-full
      ></ab-image>

      <div
        abs
        f-cer
        z-1
        inset-0
        opacity-0
        transition="all duration-300"
        hover="backdrop-blur-2 bg-white bg-opacity-30 opacity-100"
        active="duration-0 bg-opacity-60"
        class="group"
      >
        <div
          text-white
          rounded="1/2"
          wh-44
          f-cer
          bg-theme-row
          group-active="poster-pen-active"
        >
          <Write size="20" />
        </div>
      </div>
    </div>

    <div py-4>
      <div text-h3 truncate>{{ bangumi.official_title }}</div>

      <div flex="~ wrap col" pc:flex-row gap-5>
        <template v-for="i in ['season', 'group_name']" :key="i">
          <ab-tag
            v-if="bangumi[i]"
            :title="i === 'season' ? `Season ${bangumi[i]}` : bangumi[i]"
            type="primary"
            pc:max-w="1/2"
          />
        </template>
      </div>
    </div>
  </div>
</template>
