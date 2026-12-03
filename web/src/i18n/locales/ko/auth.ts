import type {enAuth} from '../en/auth';

export const koAuth = {
  'auth.login.title': '로그인',
  'auth.login.subtitle': '브라우저에서 여는 원격 데스크톱',
  'auth.login.twoStepTitle': '2단계 로그인',
  'auth.login.verifyPasskey': '패스키 또는 보안 키로 로그인을 완료하세요.',
  'auth.login.verifyTotp': '인증 앱에 표시된 코드를 입력하세요.',
  'auth.login.verifyRecovery':
    '이 주소에서는 패스키를 사용할 수 없습니다. 복구 코드를 입력하거나 패스키를 등록한 주소에서 로그인하세요.',
  'auth.login.enrollTitle': '2단계 로그인 설정',
  'auth.login.enrollPasskeySubtitle': '로그인할 때마다 패스키, 보안 키 또는 인증 앱 확인이 필요합니다.',
  'auth.login.enrollTotpSubtitle': '로그인할 때마다 인증 앱의 코드가 필요합니다.',
  'auth.login.recoveryTitle': '2단계 로그인이 켜졌습니다',
  'auth.login.recoverySubtitle': '계속하기 전에 한 가지만 확인하세요.',
  'auth.login.missingCredentials': '사용자 이름과 비밀번호를 입력하세요.',
  'auth.login.signInWithProvider': '{provider}(으)로 로그인',
  'auth.login.signInWithPasskey': '패스키로 로그인',

  'auth.steps.enterCode': '코드를 입력하세요.',
  'auth.steps.enterAppCode': '인증 앱의 코드를 입력하세요.',
  'auth.steps.usePasskey': '패스키 사용',
  'auth.steps.useCodeInstead': '대신 코드 사용',
  'auth.steps.useRecoveryInstead': '대신 복구 코드 사용',
  'auth.steps.backToSignIn': '로그인으로 돌아가기',
  'auth.steps.usePasskeyInstead': '대신 패스키 사용',
  'auth.steps.addPasskeyAndSignIn': '패스키 추가 후 로그인',
  'auth.steps.useAuthenticatorApp': '인증 앱 사용',
  'auth.steps.turnOnAndSignIn': '켜고 로그인',
  'auth.steps.savedContinue': '저장했습니다, 계속',

  'auth.codeField.defaultLabel': '코드',
  'auth.codeField.recoveryLabel': '복구 코드',
  'auth.codeField.recoveryDescription': '2단계 로그인을 설정할 때 저장한 코드 중 하나입니다.',
  'auth.codeField.appDescription': '인증 앱에 표시되는 6자리 코드입니다.',
  'auth.codeField.useApp': '인증 앱 사용',
  'auth.codeField.useRecovery': '복구 코드 사용',

  'auth.password.rule': '최소 {min}자 이상이어야 합니다.',
  'auth.password.changeTitle': '비밀번호 변경',
  'auth.password.current': '현재 비밀번호',
  'auth.password.new': '새 비밀번호',
  'auth.password.newDescription': '{rule} 모든 기기에서 로그아웃됩니다.',
  'auth.password.confirm': '새 비밀번호 확인',
  'auth.password.mismatch': '비밀번호가 일치하지 않습니다.',
  'auth.password.changedToast': '비밀번호가 변경되었습니다. 새 비밀번호로 로그인하세요.',

  'auth.passkey.defaultName': '패스키',
  'auth.passkey.nameDescription': '나중에 구분할 수 있도록 기기나 보안 키 이름 등을 입력하세요.',
  'auth.passkey.nameTooLong': '최대 {max}자까지 입력할 수 있습니다.',
  'auth.passkey.chooseShorterName': '더 짧은 이름을 입력하세요.',
  'auth.passkey.descriptionNever': '{rpId}에서 작동 · 추가됨: {added} · 사용 기록 없음',
  'auth.passkey.descriptionUsed': '{rpId}에서 작동 · 추가됨: {added} · 마지막 사용: {lastUsed}',

  'auth.totp.scanPrompt': '휴대전화의 인증 앱으로 이 QR 코드를 스캔한 뒤 표시되는 코드를 입력하세요.',
  'auth.totp.qrAlt': '인증 앱에 이 계정을 추가하기 위한 QR 코드',
  'auth.totp.manualKeyPrompt': '스캔할 수 없다면 앱에 이 키를 직접 입력하세요.',
  'auth.totp.codeFromApp': '앱의 코드',

  'auth.recovery.bannerTitle': '복구 코드를 저장하세요',
  'auth.recovery.bannerDescription':
    '휴대전화나 패스키를 분실한 경우 각 코드로 한 번씩 로그인할 수 있습니다. 이 코드는 다시 표시되지 않습니다.',
  'auth.recovery.blockTitle': '복구 코드',
  'auth.recovery.fileTitle': '{account} 계정의 molcajete 복구 코드',
  'auth.recovery.fileNote': '패스키나 인증 앱을 사용할 수 없을 때 각 코드로 한 번씩 로그인할 수 있습니다.',

  'auth.twoStep.title': '2단계 로그인',
  'auth.twoStep.loadError': '2단계 로그인 정보를 불러올 수 없습니다',
  'auth.twoStep.requiredNotice': '관리자가 이 계정에 2단계 로그인을 필수로 설정했습니다.',
  'auth.twoStep.passkeysHeading': '패스키 및 보안 키',
  'auth.twoStep.passkeysDescription':
    '비밀번호 입력 후 지문, 얼굴 인식, 화면 잠금, 휴대전화 또는 보안 키를 사용합니다. 패스키만으로 바로 로그인할 수도 있습니다.',
  'auth.twoStep.removeLastHint': '패스키를 제거하려면 먼저 다른 패스키를 추가하거나 인증 앱을 설정하세요.',
  'auth.twoStep.addPasskey': '패스키 추가',
  'auth.twoStep.browserCannotAddPasskey': '이 브라우저에서는 패스키를 추가할 수 없습니다.',
  'auth.twoStep.addressCannotAddPasskey':
    '이 주소에서는 패스키를 추가할 수 없습니다. 기본 주소에서 사이트를 열어 추가하세요.',
  'auth.twoStep.appHeading': '인증 앱',
  'auth.twoStep.appOn': '켜짐: 비밀번호 입력 후 휴대전화의 인증 앱 코드를 입력할 수 있습니다.',
  'auth.twoStep.appOff': '꺼짐: 설정하면 비밀번호 입력 후 인증 앱 코드를 사용할 수 있습니다.',
  'auth.twoStep.setUp': '설정',
  'auth.twoStep.turnOff': '끄기',
  'auth.twoStep.turnOn': '켜기',
  'auth.twoStep.recoveryHeading': '복구 코드',
  'auth.twoStep.noRecoveryCodesLeft': '남은 복구 코드가 없습니다',
  'auth.twoStep.oneRecoveryCodeWarning': '복구 코드가 1개만 남았습니다',
  'auth.twoStep.manyRecoveryCodesWarning': '복구 코드가 {count}개만 남았습니다',
  'auth.twoStep.recoveryWarningDescription':
    '휴대전화나 패스키를 분실해도 로그인할 수 있도록 새 코드를 발급받으세요.',
  'auth.twoStep.oneRecoveryCodeLeft': '복구 코드 1개 남음.',
  'auth.twoStep.manyRecoveryCodesLeft': '복구 코드 {count}개 남음.',
  'auth.twoStep.newRecoveryCodes': '새 복구 코드 발급',
  'auth.twoStep.summaryBoth':
    '2단계 로그인이 켜져 있습니다. 비밀번호 입력 후 패스키 또는 인증 앱 코드를 사용합니다.',
  'auth.twoStep.summaryPasskeys': '2단계 로그인이 켜져 있습니다. 비밀번호 입력 후 패스키를 사용합니다.',
  'auth.twoStep.summaryApp': '2단계 로그인이 켜져 있습니다. 비밀번호 입력 후 인증 앱 코드를 입력합니다.',
  'auth.twoStep.summaryOff':
    '2단계 로그인이 꺼져 있습니다. 비밀번호만으로 계정이 열리지 않도록 패스키를 추가하거나 인증 앱을 설정하세요.',
  'auth.twoStep.appOnToast': '인증 앱이 켜졌습니다.',
  'auth.twoStep.appOffToast': '인증 앱이 꺼졌습니다.',
  'auth.twoStep.twoStepOffToast': '2단계 로그인이 꺼졌습니다.',
  'auth.twoStep.disableWithPasskeys':
    '인증 앱을 끄려면 코드를 입력하세요. 이후에는 비밀번호 다음에 패스키를 사용하게 됩니다.',
  'auth.twoStep.disableAll':
    '2단계 로그인을 끄려면 코드를 입력하세요. 이후에는 비밀번호로만 로그인하게 됩니다.',
  'auth.twoStep.newCodesWithApp':
    '새 복구 코드를 만들려면 코드를 입력하세요. 기존 코드는 사용할 수 없게 됩니다.',
  'auth.twoStep.newCodesRecoveryOnly':
    '새 복구 코드를 만들려면 기존 복구 코드 중 하나를 입력하세요. 기존 코드는 사용할 수 없게 됩니다.',
  'auth.twoStep.makeNewCodes': '새 코드 만들기',
  'auth.twoStep.savedCodes': '저장했습니다',
  'auth.twoStep.addedPasskeyToast': '패스키를 추가했습니다.',
  'auth.twoStep.removedPasskeyToast': '{name}을(를) 제거했습니다.',
  'auth.twoStep.removeLastPasskey':
    '{name}을(를) 제거하려면 복구 코드를 입력하세요. 마지막 패스키이므로 2단계 로그인이 꺼지고 이후에는 비밀번호로만 로그인하게 됩니다.',
  'auth.twoStep.removePasskeyConfirm': '{name}을(를) 제거할까요? 더 이상 이 패스키로 로그인할 수 없습니다.',
  'auth.twoStep.add': '추가',
  'auth.twoStep.addPasskeyPrompt':
    '브라우저에서 패스키를 저장할 위치(이 기기, 휴대전화 또는 보안 키)를 묻습니다.',

  'auth.loginError.expired': '로그인이 너무 오래 걸렸거나 다른 브라우저에서 시작되었습니다. 다시 시도하세요.',
  'auth.loginError.cancelled': '로그인이 취소되었습니다.',
  'auth.loginError.unavailable': '지금은 ID 공급자에 연결할 수 없습니다. 나중에 다시 시도하세요.',
  'auth.loginError.no_username': 'ID 공급자가 사용자 이름을 전달하지 않았습니다. 관리자에게 문의하세요.',
  'auth.loginError.disabled': '계정이 비활성화되었습니다. 관리자에게 문의하세요.',
  'auth.loginError.not_allowed': '아직 이 서비스에 계정이 없습니다. 관리자에게 문의하세요.',
  'auth.loginError.username_taken':
    '이 사용자 이름은 이미 다른 계정에서 사용 중입니다. 관리자에게 문의하세요.',
  'auth.loginError.failed': '로그인에 실패했습니다. 다시 시도하세요.',

  'auth.webauthn.invalidState': '이 패스키 또는 보안 키는 이미 계정에 등록되어 있습니다.',
  'auth.webauthn.security': '이 주소에서는 패스키를 사용할 수 없습니다.',
  'auth.webauthn.notSupported': '이 브라우저 또는 기기에서는 여기에서 패스키를 사용할 수 없습니다.',
} as const satisfies Record<keyof typeof enAuth, string>;
