import FilesArea from '../components/files/FilesArea.vue'
import GitView from '../components/git/GitView.vue'
import PullsView from '../components/pulls/PullsView.vue'
import { countToDealWith, hasGitHost } from '../pulls'
import { texts } from '../texts'
import { addRightView } from './rightView'

addRightView({
  id: 'files',
  icon: 'files',
  label: texts.files,
  count: () => 0,
  countLabel: () => '',
  shown: () => true,
  component: FilesArea,
})

addRightView({
  id: 'pulls',
  icon: 'pulls',
  label: texts.pulls,
  count: countToDealWith,
  countLabel: texts.pullsToDealWith,
  shown: hasGitHost,
  component: PullsView,
})

addRightView({
  id: 'git',
  icon: 'branch',
  label: texts.git,
  count: () => 0,
  countLabel: () => '',
  shown: () => true,
  component: GitView,
})
