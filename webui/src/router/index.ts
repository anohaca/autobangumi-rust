import { createRouter, createWebHashHistory } from 'vue-router/auto';
import { useAuthState } from '@/hooks/useAuthState';

const router = createRouter({
  history: createWebHashHistory(),
});

router.beforeEach((to) => {
  const { isLoggedIn } = useAuthState();

  if (!isLoggedIn.value && to.path !== '/login') {
    return { name: 'Login' };
  } else if (isLoggedIn.value && to.path === '/login') {
    return { name: 'Index' };
  }
});

export { router };
