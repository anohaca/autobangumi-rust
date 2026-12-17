import { createSharedComposable } from '@vueuse/core';

/**
 * Process-local authentication state.
 *
 * The server cookie/session is the source of truth. We deliberately do not
 * persist this flag to localStorage because a persisted UI flag can outlive
 * the authenticated server session.
 */
export const useAuthState = createSharedComposable(() => {
  const isLoggedIn = ref(false);
  const isAuthReady = ref(false);

  return {
    isLoggedIn,
    isAuthReady,
  };
});
