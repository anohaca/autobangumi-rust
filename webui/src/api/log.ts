import type { ApiSuccess } from '#/api';
import { apiRequest, axios } from '@/utils/axios';

export const apiLog = {
  async getLog(offset = 0) {
    const { data, headers } = await axios.get<string>('api/v1/log', {
      params: { offset },
      responseType: 'text',
    });
    const nextOffset = Number(headers['x-log-offset']);
    if (!Number.isFinite(nextOffset)) {
      return {
        data,
        offset: new TextEncoder().encode(data).byteLength,
        reset: true,
      };
    }

    return {
      data,
      offset: nextOffset,
      reset: headers['x-log-reset'] === '1',
    };
  },

  async clearLog() {
    return apiRequest.delete<ApiSuccess>('api/v1/log/clear');
  },
};
