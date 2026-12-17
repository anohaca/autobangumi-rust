import { useClipboard, useIntervalFn } from '@vueuse/core';

export const useLogStore = defineStore('log', () => {
  const message = useMessage();
  const { isLoggedIn } = useAuth();
  const { t } = useMyI18n();

  const log = ref('');
  const offset = ref(0);
  let loading = false;
  let revision = 0;

  function getLog() {
    if (isLoggedIn.value && !loading) {
      loading = true;
      const currentRevision = revision;
      apiLog
        .getLog(offset.value)
        .then((res) => {
          if (currentRevision !== revision) return;
          log.value = res.reset ? res.data : log.value + res.data;
          offset.value = res.offset;
        })
        .finally(() => {
          loading = false;
        });
    }
  }

  const { execute: reset } = useApi(apiLog.clearLog, {
    showMessage: true,
    onSuccess() {
      revision += 1;
      log.value = '';
      offset.value = 0;
    },
  });

  const { pause: offUpdate, resume: onUpdate } = useIntervalFn(getLog, 10000, {
    immediate: false,
    immediateCallback: true,
  });

  function copy() {
    const { copy: copyLog, isSupported } = useClipboard({
      source: log.value,
      legacy: true,
    });

    if (isSupported.value) {
      copyLog();
      message.success(t('notify.copy_success'));
    } else {
      message.error(t('notify.copy_failed'));
    }
  }

  return {
    log,
    getLog,
    reset,
    onUpdate,
    offUpdate,
    copy,
  };
});
