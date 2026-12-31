import FilesArea from '../components/files/FilesArea.vue'
import GitView from '../components/git/GitView.vue'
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
  id: 'git',
  icon: 'branch',
  label: texts.git,
  count: () => 0,
  countLabel: () => '',
  shown: () => true,
  component: GitView,
})
