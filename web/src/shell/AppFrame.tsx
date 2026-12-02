// Built from the Astryx `shell-side-nav` page template.
import {useState, type ReactNode} from 'react';
import {AppShell} from '@astryxdesign/core/AppShell';
import {SideNav, SideNavHeading, SideNavItem, SideNavSection} from '@astryxdesign/core/SideNav';
import {
  ComputerDesktopIcon,
  UsersIcon,
  UserGroupIcon,
  KeyIcon,
  ArrowRightStartOnRectangleIcon,
  UserCircleIcon,
  FilmIcon,
  ClipboardDocumentListIcon,
  SignalIcon,
  ClockIcon,
  CommandLineIcon,
  ShieldCheckIcon,
} from '@heroicons/react/24/outline';
import {api, type Me} from '../api';
import {useApiData} from '../useApiData';
import {href, type Route} from '../route';
import Logo from './Logo';
import ChangePasswordDialog from '../auth/ChangePasswordDialog';
import TwoStepDialog from '../auth/TwoStepDialog';

type Props = {
  user: Me;
  route: Route;
  onSignOut: () => void;
  children: ReactNode;
};

export default function AppFrame({user, route, onSignOut, children}: Props) {
  const [isPasswordOpen, setIsPasswordOpen] = useState(false);
  const [isTwoStepOpen, setIsTwoStepOpen] = useState(false);
  const settings = useApiData(api.settings);
  // Users see the recordings they made from the session menu, while the gateway records.
  const hasOwnRecordings = !user.isAdmin && settings.status === 'ready' && settings.data.recordings;

  return (
    <AppShell
      contentPadding={0}
      sideNav={
        <SideNav
          collapsible
          resizable={{defaultWidth: 260, minWidth: 220, maxWidth: 360, autoSaveId: 'molcajete-sidenav'}}
          header={
            <SideNavHeading heading="molcajete" icon={<Logo size={24} />} headingHref={href.connections} />
          }
          footer={
            <SideNavSection title="Account" isHeaderHidden>
              <SideNavItem label={user.username} icon={UserCircleIcon} isDisabled />
              <SideNavItem
                label="API tokens"
                icon={CommandLineIcon}
                href={href.tokens}
                isSelected={route.name === 'tokens'}
              />
              {user.hasPassword && (
                <SideNavItem label="Change password" icon={KeyIcon} onClick={() => setIsPasswordOpen(true)} />
              )}
              {/* Single sign-on leaves the second step to the identity provider. */}
              {user.passwordSignIn && (
                <SideNavItem
                  label="Two-step sign-in"
                  icon={ShieldCheckIcon}
                  onClick={() => setIsTwoStepOpen(true)}
                />
              )}
              <SideNavItem label="Sign out" icon={ArrowRightStartOnRectangleIcon} onClick={onSignOut} />
            </SideNavSection>
          }>
          <SideNavSection title="Menu" isHeaderHidden>
            <SideNavItem
              label="Connections"
              icon={ComputerDesktopIcon}
              href={href.connections}
              isSelected={route.name === 'connections'}
            />
            {hasOwnRecordings && (
              <SideNavItem
                label="Recordings"
                icon={FilmIcon}
                href={href.recordings}
                isSelected={route.name === 'recordings'}
              />
            )}
            {user.isAdmin && (
              <>
                <SideNavItem
                  label="Users"
                  icon={UsersIcon}
                  href={href.users}
                  isSelected={route.name === 'users'}
                />
                <SideNavItem
                  label="Groups"
                  icon={UserGroupIcon}
                  href={href.groups}
                  isSelected={route.name === 'groups'}
                />
                <SideNavItem
                  label="Active sessions"
                  icon={SignalIcon}
                  href={href.activeSessions}
                  isSelected={route.name === 'activeSessions'}
                />
                <SideNavItem
                  label="Connection history"
                  icon={ClockIcon}
                  href={href.history}
                  isSelected={route.name === 'history'}
                />
                <SideNavItem
                  label="Recordings"
                  icon={FilmIcon}
                  href={href.recordings}
                  isSelected={route.name === 'recordings'}
                />
                <SideNavItem
                  label="Audit log"
                  icon={ClipboardDocumentListIcon}
                  href={href.audit}
                  isSelected={route.name === 'audit'}
                />
              </>
            )}
          </SideNavSection>
        </SideNav>
      }>
      {children}
      <ChangePasswordDialog isOpen={isPasswordOpen} onOpenChange={setIsPasswordOpen} onChanged={onSignOut} />
      <TwoStepDialog isOpen={isTwoStepOpen} onOpenChange={setIsTwoStepOpen} username={user.username} />
    </AppShell>
  );
}
