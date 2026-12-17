import Axios from 'axios';
import type { AxiosError, AxiosRequestConfig, AxiosResponse } from 'axios';
import type { ApiSuccess, StatusCode } from '#/api';

export const axios = Axios.create({
  withCredentials: true,
});

/** Return response data consistently for all API modules. */
export const apiRequest = {
  get<T>(url: string, config?: AxiosRequestConfig) {
    return axios.get<T>(url, config).then(({ data }) => data);
  },

  post<T>(url: string, body?: unknown, config?: AxiosRequestConfig) {
    return axios.post<T>(url, body, config).then(({ data }) => data);
  },

  patch<T>(url: string, body?: unknown, config?: AxiosRequestConfig) {
    return axios.patch<T>(url, body, config).then(({ data }) => data);
  },

  delete<T>(url: string, config?: AxiosRequestConfig) {
    return axios.delete<T>(url, config).then(({ data }) => data);
  },
};

axios.interceptors.response.use(
  (res: AxiosResponse) => res,
  (err: AxiosError<ApiSuccess>) => {
    const status = err.response?.status as StatusCode;
    const payload = err.response?.data as
      | (ApiSuccess & { detail?: string })
      | undefined;
    const msg_en = payload?.msg_en ?? payload?.detail ?? '';
    const msg_zh = payload?.msg_zh ?? payload?.detail ?? '';

    const error = {
      status,
      msg_en,
      msg_zh,
    };

    return Promise.reject(error);
  }
);
