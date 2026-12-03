export const enAuth = {
  'auth.login.title': 'Sign in',
  'auth.login.subtitle': 'Remote desktops in your browser',
  'auth.login.twoStepTitle': 'Two-step sign-in',
  'auth.login.verifyPasskey': 'Use your passkey or security key to finish signing in.',
  'auth.login.verifyTotp': 'Enter the code from your authenticator app.',
  'auth.login.verifyRecovery':
    'Your passkey does not work here. Enter one of your recovery codes, or sign in at the address where you added your passkey.',
  'auth.login.enrollTitle': 'Set up two-step sign-in',
  'auth.login.enrollPasskeySubtitle':
    'Your account needs a passkey, a security key or an authenticator app each time you sign in.',
  'auth.login.enrollTotpSubtitle':
    'Your account needs a code from an authenticator app each time you sign in.',
  'auth.login.recoveryTitle': 'Two-step sign-in is on',
  'auth.login.recoverySubtitle': 'One more thing before you continue.',
  'auth.login.missingCredentials': 'Enter your username and password.',
  'auth.login.signInWithProvider': 'Sign in with {provider}',
  'auth.login.signInWithPasskey': 'Sign in with a passkey',

  'auth.steps.enterCode': 'Enter the code.',
  'auth.steps.enterAppCode': 'Enter the code from your authenticator app.',
  'auth.steps.usePasskey': 'Use your passkey',
  'auth.steps.useCodeInstead': 'Use a code instead',
  'auth.steps.useRecoveryInstead': 'Use a recovery code instead',
  'auth.steps.backToSignIn': 'Back to sign in',
  'auth.steps.usePasskeyInstead': 'Use your passkey instead',
  'auth.steps.addPasskeyAndSignIn': 'Add a passkey and sign in',
  'auth.steps.useAuthenticatorApp': 'Use an authenticator app',
  'auth.steps.turnOnAndSignIn': 'Turn on and sign in',
  'auth.steps.savedContinue': 'I saved them, continue',

  'auth.codeField.defaultLabel': 'Code',
  'auth.codeField.recoveryLabel': 'Recovery code',
  'auth.codeField.recoveryDescription': 'One of the codes you saved when you set up two-step sign-in.',
  'auth.codeField.appDescription': 'The 6-digit code your authenticator app shows.',
  'auth.codeField.useApp': 'Use the authenticator app',
  'auth.codeField.useRecovery': 'Use a recovery code',

  'auth.password.rule': 'At least {min} characters.',
  'auth.password.changeTitle': 'Change password',
  'auth.password.current': 'Current password',
  'auth.password.new': 'New password',
  'auth.password.newDescription': '{rule} You will be signed out everywhere.',
  'auth.password.confirm': 'Confirm new password',
  'auth.password.mismatch': 'The passwords do not match.',
  'auth.password.changedToast': 'Password changed. Sign in with the new password.',

  'auth.passkey.defaultName': 'Passkey',
  'auth.passkey.nameDescription': 'To recognize it later, for example the device or key it is on.',
  'auth.passkey.nameTooLong': 'Use at most {max} characters.',
  'auth.passkey.chooseShorterName': 'Choose a shorter name.',
  'auth.passkey.descriptionNever': 'Works at {rpId} · Added {added} · Never used',
  'auth.passkey.descriptionUsed': 'Works at {rpId} · Added {added} · Last used {lastUsed}',

  'auth.totp.scanPrompt':
    'Scan this QR code with an authenticator app on your phone, then enter the code it shows.',
  'auth.totp.qrAlt': 'QR code to add this account to your authenticator app',
  'auth.totp.manualKeyPrompt': 'Cannot scan it? Enter this key in the app instead.',
  'auth.totp.codeFromApp': 'Code from the app',

  'auth.recovery.bannerTitle': 'Save your recovery codes',
  'auth.recovery.bannerDescription':
    'If you lose your phone or your passkey, each code signs you in once instead. They are not shown again.',
  'auth.recovery.blockTitle': 'Recovery codes',
  'auth.recovery.fileTitle': 'molcajete recovery codes for {account}',
  'auth.recovery.fileNote':
    'Each code signs you in once, when you cannot use your passkey or authenticator app.',

  'auth.twoStep.title': 'Two-step sign-in',
  'auth.twoStep.loadError': 'Could not load two-step sign-in',
  'auth.twoStep.requiredNotice': 'Your administrator requires two-step sign-in for your account.',
  'auth.twoStep.passkeysHeading': 'Passkeys and security keys',
  'auth.twoStep.passkeysDescription':
    'Use your fingerprint, face or screen lock, your phone, or a security key after your password. You can also sign in with a passkey alone.',
  'auth.twoStep.removeLastHint':
    'To remove your passkey, add another one or set up an authenticator app first.',
  'auth.twoStep.addPasskey': 'Add a passkey',
  'auth.twoStep.browserCannotAddPasskey': 'This browser cannot add a passkey.',
  'auth.twoStep.addressCannotAddPasskey':
    'Passkeys cannot be added at this address. Open this site at its main address to add one.',
  'auth.twoStep.appHeading': 'Authenticator app',
  'auth.twoStep.appOn': 'On: you can enter a code from the app on your phone after your password.',
  'auth.twoStep.appOff': 'Off. Set it up to enter a code from an app on your phone after your password.',
  'auth.twoStep.setUp': 'Set up',
  'auth.twoStep.turnOff': 'Turn off',
  'auth.twoStep.turnOn': 'Turn on',
  'auth.twoStep.recoveryHeading': 'Recovery codes',
  'auth.twoStep.noRecoveryCodesLeft': 'You have no recovery codes left',
  'auth.twoStep.oneRecoveryCodeWarning': 'Only 1 recovery code left',
  'auth.twoStep.manyRecoveryCodesWarning': 'Only {count} recovery codes left',
  'auth.twoStep.recoveryWarningDescription':
    'Make new ones so you can still sign in if you lose your phone or your passkey.',
  'auth.twoStep.oneRecoveryCodeLeft': '1 recovery code left.',
  'auth.twoStep.manyRecoveryCodesLeft': '{count} recovery codes left.',
  'auth.twoStep.newRecoveryCodes': 'New recovery codes',
  'auth.twoStep.summaryBoth':
    'Two-step sign-in is on. After your password, you use a passkey or a code from your authenticator app.',
  'auth.twoStep.summaryPasskeys': 'Two-step sign-in is on. After your password, you use a passkey.',
  'auth.twoStep.summaryApp':
    'Two-step sign-in is on. After your password, you enter a code from your authenticator app.',
  'auth.twoStep.summaryOff':
    'Two-step sign-in is off. Add a passkey or set up an authenticator app, so your password alone cannot open your account.',
  'auth.twoStep.appOnToast': 'The authenticator app is on.',
  'auth.twoStep.appOffToast': 'The authenticator app is off.',
  'auth.twoStep.twoStepOffToast': 'Two-step sign-in is off.',
  'auth.twoStep.disableWithPasskeys':
    'Enter a code to turn off the authenticator app. After your password, you then use your passkey.',
  'auth.twoStep.disableAll':
    'Enter a code to turn off two-step sign-in. You will sign in with your password only.',
  'auth.twoStep.newCodesWithApp':
    'Enter a code to make new recovery codes. The ones you have now stop working.',
  'auth.twoStep.newCodesRecoveryOnly':
    'Enter one of your recovery codes to make new ones. The ones you have now stop working.',
  'auth.twoStep.makeNewCodes': 'Make new codes',
  'auth.twoStep.savedCodes': 'I saved them',
  'auth.twoStep.addedPasskeyToast': 'Added the passkey.',
  'auth.twoStep.removedPasskeyToast': 'Removed {name}.',
  'auth.twoStep.removeLastPasskey':
    'Enter one of your recovery codes to remove {name}. It is your last passkey, so two-step sign-in turns off and you sign in with your password only.',
  'auth.twoStep.removePasskeyConfirm': 'Remove {name}? You can no longer sign in with it.',
  'auth.twoStep.add': 'Add',
  'auth.twoStep.addPasskeyPrompt':
    'Your browser then asks where to keep the passkey: on this device, on your phone, or on a security key.',

  'auth.loginError.expired': 'The sign-in took too long or was started in another browser. Try again.',
  'auth.loginError.cancelled': 'Sign-in was cancelled.',
  'auth.loginError.unavailable': 'The identity provider cannot be reached right now. Try again later.',
  'auth.loginError.no_username':
    'Your identity provider did not say which username to use. Ask an administrator.',
  'auth.loginError.disabled': 'Your account is disabled. Ask an administrator.',
  'auth.loginError.not_allowed': 'You do not have an account here yet. Ask an administrator.',
  'auth.loginError.username_taken': 'Your username belongs to another account here. Ask an administrator.',
  'auth.loginError.failed': 'Sign-in failed. Try again.',

  'auth.webauthn.invalidState': 'This passkey or security key is already set up for your account.',
  'auth.webauthn.security': 'Passkeys cannot be used at this address.',
  'auth.webauthn.notSupported': 'This browser or device cannot use a passkey here.',
} as const;
