import { lazy, Suspense, type ReactNode } from 'react'
import { Navigate, Route, Routes } from 'react-router-dom'
import HoverTooltip from './components/HoverTooltip'
import Layout from './components/Layout'
import ProtectedRoute from './components/ProtectedRoute'
import VersionUpdateModal from './components/VersionUpdateModal'
import LoginPage from './pages/LoginPage'
import OtpPage from './pages/OtpPage'

const DashboardPage = lazy(() => import('./pages/DashboardPage'))
const MarketDeskPage = lazy(() => import('./pages/MarketDeskPage'))
const AccountPage = lazy(() => import('./pages/AccountPage'))
const PositionsPage = lazy(() => import('./pages/PositionsPage'))
const AdminPage = lazy(() => import('./pages/AdminPage'))
const AutoTradePage = lazy(() => import('./pages/AutoTradePage'))
const SettingsPage = lazy(() => import('./pages/SettingsPage'))
const QuantPage = lazy(() => import('./pages/QuantPage'))

function page(content: ReactNode) {
  return <Suspense fallback={<div className="placeholder muted" role="status">화면을 불러오는 중…</div>}>{content}</Suspense>
}

export default function App() {
  return (
    <>
      <HoverTooltip />
      <VersionUpdateModal />
      <Routes>
        <Route path="/login" element={<LoginPage />} />
        <Route path="/otp" element={<OtpPage />} />
        <Route element={<ProtectedRoute />}>
          <Route element={<Layout />}>
            <Route path="/" element={page(<DashboardPage />)} />
            <Route path="/desk" element={page(<MarketDeskPage />)} />
            <Route path="/quant" element={page(<QuantPage />)} />
            <Route path="/account" element={page(<AccountPage />)} />
            <Route path="/positions" element={page(<PositionsPage />)} />
            <Route path="/admin" element={page(<AdminPage />)} />
            <Route path="/orders" element={<Navigate to="/account" replace />} />
            <Route path="/auto" element={page(<AutoTradePage />)} />
            <Route path="/settings" element={page(<SettingsPage />)} />
          </Route>
        </Route>
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </>
  )
}
