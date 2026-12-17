import type { Config } from '#/config';
import type { ApiSuccess } from '#/api';
import { apiRequest } from '@/utils/axios';

export const apiConfig = {
  /**
   * 获取 config 数据
   */
  async getConfig() {
    return apiRequest.get<Config>('api/v1/config/get');
  },

  /**
   * 更新 config 数据
   * @param newConfig - 需要更新的 config
   */
  async updateConfig(newConfig: Config) {
    return apiRequest.patch<ApiSuccess>('api/v1/config/update', newConfig);
  },
};
