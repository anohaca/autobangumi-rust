import type { ApiError } from '#/api';
import { useAuthState } from '@/hooks/useAuthState';

type AnyAsyncFuntion<TData = any> = (...args: any[]) => Promise<TData>;

interface Options<T = any> {
  showMessage?: boolean;
  onBeforeExecute?: () => void;
  onSuccess?: (data: T) => void | Promise<void>;
  onError?: (error: any) => void;
  onFinally?: () => void;
}

export function useApi<
  TApi extends AnyAsyncFuntion = AnyAsyncFuntion,
  TData = Awaited<ReturnType<TApi>>
>(
  api: TApi,
  {
    showMessage = true,
    onBeforeExecute,
    onSuccess,
    onError,
    onFinally,
  }: Options = {}
) {
  const data = ref<TData>();
  const isLoading = ref(false);

  const message = useMessage();
  const { returnUserLangMsg, returnUserLangText } = useMyI18n();
  const { isLoggedIn } = useAuthState();

  async function execute(...params: Parameters<TApi>) {
    onBeforeExecute?.();

    try {
      isLoading.value = true;
      const res = await api(...params);
      data.value = res;

      await onSuccess?.(res);

      if (
        showMessage &&
        res !== null &&
        typeof res === 'object' &&
        'msg_en' in res
      ) {
        message.success(returnUserLangMsg(res));
      }
      return { ok: true as const, data: res };
    } catch (err) {
      const error = err as ApiError;
      if (error.status === 401) isLoggedIn.value = false;
      onError?.(error);

      if (showMessage) {
        const errorMsg = returnUserLangText({
          en: error.msg_en || 'Request failed.',
          'zh-CN': error.msg_zh || '请求失败。',
        });
        message.error(errorMsg);
      }

      return { ok: false as const, error };
    } finally {
      isLoading.value = false;
      onFinally?.();
    }
  }

  return {
    data,
    isLoading,

    execute,
  };
}
