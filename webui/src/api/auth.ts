import type { LoginSuccess, Update } from '#/auth';
import type { ApiSuccess } from '#/api';
import { apiRequest } from '@/utils/axios';

export const apiAuth = {
  async login(username: string, password: string) {
    const formData = new URLSearchParams({
      username,
      password,
    });

    return apiRequest.post<LoginSuccess>('api/v1/auth/login', formData, {
      headers: {
        'Content-Type': 'application/x-www-form-urlencoded',
      },
    });
  },

  async refresh() {
    return apiRequest.post<LoginSuccess>('api/v1/auth/refresh_token');
  },

  async logout() {
    return apiRequest.post<ApiSuccess>('api/v1/auth/logout');
  },

  async update(username: string, password: string) {
    return apiRequest.post<Update>('api/v1/auth/update', {
      username,
      password,
    });
  },
};
