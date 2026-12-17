import { createSharedComposable } from '@vueuse/core';
import type { User } from '#/auth';
import type { ApiError } from '#/api';
import { router } from '@/router';
import { useAuthState } from '@/hooks/useAuthState';

export const useAuth = createSharedComposable(() => {
  const message = useMessage();
  const { t, returnUserLangText } = useMyI18n();

  const { isLoggedIn, isAuthReady } = useAuthState();

  watch(isLoggedIn, (v) => {
    if (v) {
      router.replace({ name: 'Index' });
    } else {
      router.replace({ name: 'Login' });
    }
  });

  const user = reactive<User>({
    username: '',
    password: '',
  });

  function clearUser() {
    user.username = '';
    user.password = '';
  }

  function formVerify() {
    if (user.username === '') {
      message.warning(t('notify.please_enter', [t('topbar.profile.username')]));
      return false;
    } else if (user.password === '') {
      message.warning(t('notify.please_enter', [t('topbar.profile.password')]));
      return false;
    } else if (user.password.length < 8) {
      message.error(t('notify.password_length_error'));
      return false;
    }

    return true;
  }

  function login() {
    if (!formVerify()) return;

    apiAuth
      .login(user.username, user.password)
      .then(() => {
        isLoggedIn.value = true;
        clearUser();
        message.success(t('notify.login_success'));
      })
      .catch((err: ApiError) => {
        isLoggedIn.value = false;
        if (err.status === 404) {
          message.error(t('notify.please_update'));
        } else if (err.msg_en || err.msg_zh) {
          message.error(
            returnUserLangText({ en: err.msg_en, 'zh-CN': err.msg_zh })
          );
        }
      });
  }

  const { execute: logout } = useApi(apiAuth.logout, {
    showMessage: true,
    onSuccess() {
      clearUser();
      isLoggedIn.value = false;
    },
  });

  async function refresh() {
    try {
      await apiAuth.refresh();
      isLoggedIn.value = true;
      return true;
    } catch {
      isLoggedIn.value = false;
      return false;
    } finally {
      isAuthReady.value = true;
    }
  }

  function update() {
    if (!formVerify()) return;

    apiAuth
      .update(user.username, user.password)
      .then((res) => {
        if (res.message.toLocaleLowerCase() === 'update success') {
          clearUser();
          message.success(t('notify.update_success'));
        } else {
          user.password = '';
          message.error(t('notify.update_failed'));
        }
      })
      .catch((err: ApiError) => {
        if (err.status === 401) isLoggedIn.value = false;
        user.password = '';
        message.error(t('notify.update_failed'));
      });
  }

  return {
    isLoggedIn,
    user,

    login,
    logout,
    refresh,
    update,
  };
});
