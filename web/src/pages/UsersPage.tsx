// Users admin (operators).
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { api } from '../api/client';
import { keys } from '../api/keys';
import type { Role, User } from '../api/types';
import { useAuth } from '../auth/auth';
import { ErrorBox, Field, Loading } from '../components/ui';
import { es } from '../i18n/es';
import { formatLaPaz } from '../lib/time';

const MIN_PASSWORD = 8;

function UserRow({ user, self }: { user: User; self: boolean }) {
  const qc = useQueryClient();
  const [password, setPassword] = useState('');
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.users });
  const update = useMutation({
    mutationFn: (body: { role?: Role; password?: string }) => api.updateUser(user.id, body),
    onSuccess: () => {
      setPassword('');
      refresh();
    },
  });
  const remove = useMutation({ mutationFn: () => api.deleteUser(user.id), onSuccess: refresh });
  const pwError = password && password.length < MIN_PASSWORD ? es.users.passwordMin : null;
  return (
    <tr>
      <td>
        {user.email} {self && <span className="muted">{es.users.you}</span>}
      </td>
      <td>
        <select
          aria-label={`${es.users.role} ${user.email}`}
          value={user.role}
          disabled={self || update.isPending}
          onChange={(ev) => update.mutate({ role: ev.target.value as Role })}
        >
          <option value="viewer">{es.roles.viewer}</option>
          <option value="operator">{es.roles.operator}</option>
        </select>
      </td>
      <td className="nowrap small">{formatLaPaz(user.created_at)}</td>
      <td>
        <form
          className="row"
          onSubmit={(ev) => {
            ev.preventDefault();
            if (password && !pwError) update.mutate({ password });
          }}
        >
          <input
            type="password"
            autoComplete="new-password"
            aria-label={`${es.users.newPassword} ${user.email}`}
            placeholder={es.users.newPassword}
            value={password}
            onChange={(ev) => setPassword(ev.target.value)}
          />
          <button type="submit" className="btn-small" disabled={!password || !!pwError || update.isPending}>
            {es.app.save}
          </button>
        </form>
        {pwError && <div className="field-error">{pwError}</div>}
        <ErrorBox error={update.error ?? remove.error} />
      </td>
      <td>
        {!self && (
          <button
            type="button"
            className="btn-small btn-danger"
            onClick={() => window.confirm(es.app.confirmDelete(user.email)) && remove.mutate()}
          >
            {es.app.delete}
          </button>
        )}
      </td>
    </tr>
  );
}

export function UsersPage() {
  const { user: me } = useAuth();
  const qc = useQueryClient();
  const users = useQuery({ queryKey: keys.users, queryFn: api.users });
  const [form, setForm] = useState({ email: '', password: '', role: 'viewer' as Role });
  const [touched, setTouched] = useState(false);
  const pwError = form.password.length < MIN_PASSWORD ? es.users.passwordMin : undefined;
  const create = useMutation({
    mutationFn: () => api.createUser({ ...form, email: form.email.trim() }),
    onSuccess: () => {
      setForm({ email: '', password: '', role: 'viewer' });
      setTouched(false);
      void qc.invalidateQueries({ queryKey: keys.users });
    },
  });
  return (
    <div className="page">
      <h1>{es.users.title}</h1>
      <form
        className="filters card"
        onSubmit={(ev) => {
          ev.preventDefault();
          setTouched(true);
          if (form.email.trim() && !pwError) create.mutate();
        }}
      >
        <h3>{es.users.new}</h3>
        <Field label={es.users.email}>
          {(id) => (
            <input
              id={id}
              type="email"
              autoComplete="off"
              autoCapitalize="none"
              value={form.email}
              onChange={(ev) => setForm({ ...form, email: ev.target.value })}
            />
          )}
        </Field>
        <Field label={es.users.password} error={touched ? pwError : undefined}>
          {(id) => (
            <input id={id} type="password" autoComplete="new-password" value={form.password} onChange={(ev) => setForm({ ...form, password: ev.target.value })} />
          )}
        </Field>
        <Field label={es.users.role}>
          {(id) => (
            <select id={id} value={form.role} onChange={(ev) => setForm({ ...form, role: ev.target.value as Role })}>
              <option value="viewer">{es.roles.viewer}</option>
              <option value="operator">{es.roles.operator}</option>
            </select>
          )}
        </Field>
        <button type="submit" className="btn-primary" disabled={create.isPending}>
          {es.app.create}
        </button>
        <ErrorBox error={create.error} />
      </form>
      {users.isPending && <Loading />}
      <ErrorBox error={users.error} />
      {users.data && (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>{es.users.email}</th>
                <th>{es.users.role}</th>
                <th>{es.users.created}</th>
                <th>{es.users.password}</th>
                <th>{es.app.actions}</th>
              </tr>
            </thead>
            <tbody>
              {users.data.map((u) => (
                <UserRow key={u.id} user={u} self={u.id === me.id} />
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
