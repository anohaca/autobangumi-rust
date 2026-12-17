import type { BangumiRule } from '#/bangumi';
import { createRuleTemplate } from '#/bangumi';
import { sortById } from '@/utils/collection';

export const useBangumiStore = defineStore('bangumi', () => {
  const bangumi = ref<BangumiRule[]>();
  const editRule = reactive<{
    show: boolean;
    item: BangumiRule;
  }>({
    show: false,
    item: createRuleTemplate(),
  });

  async function getAll() {
    const res = await apiBangumi.getAll();
    const enabled = sortById(res.filter((e) => !e.deleted));
    const disabled = sortById(res.filter((e) => e.deleted));

    bangumi.value = [...enabled, ...disabled];
  }

  async function refreshData() {
    await getAll();
    editRule.show = false;
  }

  const opts = {
    showMessage: true,
    async onSuccess() {
      await refreshData();
    },
  };

  const { execute: updateRule } = useApi(apiBangumi.updateRule, opts);
  const { execute: enableRule } = useApi(apiBangumi.enableRule, opts);
  const { execute: disableRule } = useApi(apiBangumi.disableRule, opts);
  const { execute: deleteRule } = useApi(apiBangumi.deleteRule, opts);
  const { execute: refreshPoster } = useApi(apiBangumi.refreshPoster, opts);

  function openEditPopup(data: BangumiRule) {
    editRule.show = true;
    editRule.item = data;
  }

  function ruleManage(
    type: 'disable' | 'delete',
    id: number,
    deleteFile: boolean
  ) {
    switch (type) {
      case 'disable':
        disableRule(id, deleteFile);
        break;

      case 'delete':
        deleteRule(id, deleteFile);
        break;
    }
  }

  return {
    bangumi,
    editRule,

    getAll,
    updateRule,
    enableRule,
    disableRule,
    deleteRule,
    refreshPoster,
    openEditPopup,
    ruleManage,
  };
});
