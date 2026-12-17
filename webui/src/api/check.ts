import { apiRequest } from '@/utils/axios';

export const apiCheck = {
  /**
   * 检测下载器
   */
  async downloader() {
    return apiRequest.get<Boolean>('api/v1/program/check/downloader');
  },
};
