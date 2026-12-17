import type { ApiSuccess } from '#/api';
import { apiRequest } from '@/utils/axios';

export const apiProgram = {
  /**
   * 重启
   */
  async restart() {
    return apiRequest.post<ApiSuccess>('api/v1/program/restart');
  },

  /**
   * 启动
   */
  async start() {
    return apiRequest.post<ApiSuccess>('api/v1/program/start');
  },

  /**
   * 停止
   */
  async stop() {
    return apiRequest.post<ApiSuccess>('api/v1/program/stop');
  },

  /**
   * 状态
   */
  async status() {
    return apiRequest.get<{ status: boolean; version: string }>(
      'api/v1/program/status'
    );
  },

  /**
   * 终止
   */
  async shutdown() {
    return apiRequest.post<ApiSuccess>('api/v1/program/shutdown');
  },
};
